//! A portable movement score. It contains a name, timing and coordinates only.
use super::{trace, Dot, Fs, Trick};
use crate::lang::t;
use serde::{Deserialize, Serialize};
use std::{io::Read, path::PathBuf};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Score {
    pub title: String,
    pub beat_ms: u16,
    pub points: Vec<Dot>,
}

fn decode(reader: impl Read) -> Result<Score, String> {
    let mut data = Vec::new();
    reader
        .take(8193)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() > 8192 {
        return Err(t("Move files may contain up to 8 KiB.").into());
    }
    let score: Score = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    if score.title.trim().is_empty()
        || score.title.chars().count() > 32
        || score.title.chars().any(char::is_control)
        || !(1000..=8000).contains(&score.beat_ms)
        || !(2..=256).contains(&score.points.len())
        || trace(&score.points).is_none()
    {
        return Err(t("Use a name of 1–32 characters, a 1–8 second tempo and a drawable trail of 2–256 points.").into());
    }
    Ok(score)
}

fn dialog(save: bool) -> remedy_ui::host::FileDialog {
    let mut dlg = remedy_ui::host::FileDialog::default();
    dlg.title = if save { t("Export move") } else { t("Import move") }.into();
    dlg.save = save;
    dlg.filters = vec![(t("Nook movement score").into(), vec!["nookmove".into()])];
    if save {
        dlg.file_name = Some(format!("{}.nookmove", t("Movement")));
    }
    dlg
}

pub(super) fn open(fs: &Fs, ready: impl FnOnce(Score) + 'static) {
    crate::views::path_prompt::ask_path(
        fs,
        dialog(false),
        move |f, path| {
            if let Some(app) = f.app() {
                let f = f.clone();
                app.background(
                    move || {
                        std::fs::File::open(path)
                            .map_err(|e| e.to_string())
                            .and_then(decode)
                    },
                    move |result| match result {
                        Ok(score) => ready(score),
                        Err(e) => f.act(|m| m.error = Some(e)),
                    },
                );
            }
        },
        |_| {},
    );
}

pub(super) fn save(fs: &Fs, trick: &Trick) {
    let score = Score {
        title: trick.title.clone(),
        points: trick.line.to_vec(),
        beat_ms: trick.beat_ms,
    };
    crate::views::path_prompt::ask_path(
        fs,
        dialog(true),
        move |f, mut path: PathBuf| {
            if path.extension().is_none() {
                path.set_extension("nookmove");
            }
            if let Some(app) = f.app() {
                let f = f.clone();
                app.background(
                    move || {
                        let data = serde_json::to_vec_pretty(&score).map_err(|e| e.to_string())?;
                        std::fs::write(&path, data).map_err(|e| e.to_string())?;
                        Ok::<_, String>(path)
                    },
                    move |result| {
                        f.act(|m| match result {
                            Ok(path) => {
                                m.status = Some(crate::tf!("Saved move to {}", path.display()))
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
    fn imports_the_example_and_rejects_invalid_scores() {
        assert!(decode(
            include_bytes!("../../../../../docs/examples/firefly-eight.nookmove").as_slice()
        )
        .is_ok());
        assert!(
            decode(&br#"{"title":"Still","points":[[0,0],[0,0]],"beat_ms":2000}"#[..]).is_err()
        );
        assert!(decode(&[0u8; 8193][..]).is_err());
    }
}
