//! A portable postcard with its artwork embedded. No server or script is needed.
use super::{habitat, name, resident, Book, Card, Fs, RESIDENTS};
use crate::{
    lang::{t, translate},
    tf,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::{
    io::{Cursor, Read},
    path::Path,
};

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn data(mime: &str, bytes: &[u8]) -> String {
    format!("data:image/{mime};base64,{}", STANDARD.encode(bytes))
}

// Re-encode imported pixels so camera metadata and file paths do not travel with the card.
fn custom_still(root: &Path, sha: &str) -> Result<String, String> {
    let path = super::state::custom_file(root, sha).ok_or(t("Invalid artwork identifier"))?;
    let mut bytes = Vec::new();
    let max = 32 * 1024 * 1024;
    std::fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > max {
        return Err(t("Artwork is too large for a postcard.").into());
    }
    let img = freespeak_core::media::decode_checked(&bytes, 2048, 4_194_304)
        .map_err(|e| e.to_string())?;
    let mut png = Cursor::new(Vec::new());
    img.thumbnail(480, 480)
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(data("png", &png.into_inner()))
}

fn figure(book: &Book, root: &Path, id: &str) -> Result<String, String> {
    let alt = escape(&name(book, id));
    if let Some(pet) = resident(id) {
        let still = data("webp", pet.thumb);
        let animated = data("webp", pet.clips[1]);
        Ok(format!(
            r#"<picture><source media="(prefers-reduced-motion: reduce)" srcset="{still}"><img src="{animated}" alt="{alt}"></picture>"#
        ))
    } else {
        let pet = book.custom.get(id).ok_or(t("Missing resident"))?;
        let still = custom_still(root, &pet.clips[0])?;
        Ok(format!(
            r#"<picture><img src="{still}" alt="{alt}"></picture>"#
        ))
    }
}

fn render(book: &Book, root: &Path, who: &str, card: &Card) -> Result<String, String> {
    let bg = if let Some(sha) = book
        .custom
        .get(&card.host)
        .and_then(|p| p.backdrop.as_deref())
    {
        custom_still(root, sha)?
    } else {
        data(
            "webp",
            resident(&card.host).unwrap_or(&RESIDENTS[0]).backdrop,
        )
    };
    let guest = figure(book, root, who)?;
    let host = figure(book, root, &card.host)?;
    let heading = escape(&tf!("Postcard from {}", habitat(book, &card.host)));
    let nook = escape(t("The Nook"));
    let names = format!(
        "{} &amp; {}",
        escape(&name(book, who)),
        escape(&name(book, &card.host))
    );
    let text = escape(&translate(&card.caption));
    let lang = escape(crate::lang::code());
    let dir = if crate::lang::is_rtl() { "rtl" } else { "ltr" };
    Ok(format!(
        r#"<!doctype html><html lang="{lang}" dir="{dir}"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'">
<title>{heading}</title><style>
*{{box-sizing:border-box}}body{{margin:0;min-height:100vh;display:grid;place-items:center;background:#16332f;padding:22px;color:#302b23}}
article{{width:min(100%,580px);background:#fff6de;padding:14px;box-shadow:0 12px 50px #091d1b80}}
figure{{margin:0;aspect-ratio:1.6;position:relative;isolation:isolate;overflow:hidden;display:flex;align-items:flex-end;justify-content:center}}
.land{{position:absolute;inset:0;z-index:-1;width:100%;height:100%;object-fit:cover}}
picture{{width:39%;display:block}}picture img{{width:100%;display:block}}footer{{padding:16px 8px 6px}}
h1{{font:normal clamp(24px,5vw,38px) Georgia,serif;margin:0}}p{{font:18px/1.5 Georgia,serif;margin:.55em 0}}
small{{display:block;font:600 13px system-ui;color:#52655b;border-top:1px solid #c8bfa7;padding-top:10px}}
</style><article><figure><img class="land" src="{bg}" alt="">{guest}{host}</figure>
<footer><h1>{heading}</h1><p>{text}</p><small>{names} · {nook}</small></footer></article></html>"#
    ))
}

pub(super) fn save(fs: &Fs, id: &str, card: &Card) {
    let mut dialog = remedy_ui::host::FileDialog::default();
    dialog.title = t("Save postcard").into();
    dialog.save = true;
    dialog.file_name = Some(format!("{}.html", t("Nook postcard")));
    dialog.filters = vec![(t("HTML postcard").into(), vec!["html".into()])];
    let (who, card) = (id.to_owned(), card.clone());
    crate::views::path_prompt::ask_path(
        fs,
        dialog,
        move |f, mut dest| {
            if dest.extension().is_none() {
                dest.set_extension("html");
            }
            let (book, root) = (f.nook.book.borrow().clone(), f.nook.root.clone());
            if let Some(app) = f.app() {
                let f = f.clone();
                app.background(
                    move || {
                        let contents = render(&book, &root, &who, &card)?;
                        std::fs::write(&dest, contents).map_err(|e| e.to_string())?;
                        Ok::<_, String>(dest)
                    },
                    move |res| {
                        f.act(|m| match res {
                            Ok(path) => {
                                m.status = Some(tf!("Saved postcard to {}", path.display()))
                            }
                            Err(e) => m.error = Some(e),
                        })
                    },
                );
            }
        },
        |_| {},
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_card_embeds_art_and_escapes_captions() {
        let card = Card {
            host: "cinder".into(),
            caption: "A spark <escaped> & drifted.".into(),
        };
        let html = render(&Book::default(), Path::new("."), "bonus", &card).unwrap();
        assert!(html.contains("A spark &lt;escaped&gt; &amp; drifted."));
        assert_eq!(html.matches("data:image/webp;base64,").count(), 5);
        assert!(html.contains("Bonus &amp; Cinder"));
        if let Some(path) = std::env::var_os("FREESPEAK_SAMPLE_POSTCARD") {
            let card = Card {
                host: "cinder".into(),
                caption: super::super::discovery(&Book::default(), "cinder", 0).into(),
            };
            std::fs::write(
                path,
                render(&Book::default(), Path::new("."), "bonus", &card).unwrap(),
            )
            .unwrap();
        }
    }
}
