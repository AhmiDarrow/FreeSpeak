# Languages

FreeSpeak can be used in any language that someone writes a file for. A
language is one plain-text file. Nothing in it is executed.

## Choosing a language

The first time FreeSpeak starts, it uses your system's language if it has
it: the same one (`pt-BR`), or else the same language (`es` for Spanish
from Mexico). Otherwise it starts in English. That first pick is stored like
any other, so changing your system's language later does not change the app.

Pick another on the welcome screen, or later in Settings → General →
Language. The choice applies at once and is stored in your settings on this
device.

## Adding a language

1. Copy [`lang/template.flang`](../lang/template.flang). It lists every text
   the app can show, in English: first the window and the tray menu, then
   the engine's fixed error messages. The second part is long and mostly
   technical; a language is usable without it.
2. Name the copy after the language's code, for example `de.flang` or
   `pt-BR.flang`. The name may hold letters, digits, `-` and `_`.
3. Set `name` to what the language calls itself (`Deutsch`) and `code` to the
   file's name without `.flang`.
4. Write each translation between the second pair of quotes:

   ```
   "Send" = "Senden"
   "Watch {}" = "{} ansehen"
   ```

5. Put the file in the `langs` folder of your data directory
   (`%LOCALAPPDATA%\FreeSpeak\langs` on Windows,
   `~/.local/share/freespeak/langs` on Linux). It appears in the language
   list the next time the list is opened.

To ship a language with FreeSpeak for everyone, add the file to `lang/` in
the repository and list it in `SHIPPED` in
`crates/freespeak-cli/src/gui/lang.rs`.

These ship today, each shown in the picker by its own name:

| Code | Name | Plural rule | Direction |
|---|---|---|---|
| `es` | Español | `one-other` | |
| `zh-Hans` | 简体中文 | `none` | |
| `hi` | हिन्दी | `zero-one` | |
| `ar` | العربية | `arabic` | `rtl` |
| `fr` | Français | `zero-one` | |
| `pt-BR` | Português (Brasil) | `zero-one` | |
| `ru` | Русский | `slavic` | |
| `ja` | 日本語 | `none` | |
| `de` | Deutsch | `one-other` | |
| `bn` | বাংলা | `zero-one` | |

They were written with machine help and have not yet been checked by native
speakers; corrections are welcome. A system set to Chinese in Traditional
script (`zh-TW`, `zh-HK`, `zh-Hant`) starts in English rather than
Simplified Chinese until a `zh-Hant` file exists; Simplified can still be
picked by hand.

## Rules of the file

- A line is a comment (`#`), a heading (`name`, `code`, `font`, `plural`,
  `direction`), or `"English" = "Translation"`.
- `direction = "rtl"` marks a language written right to left, such as
  Arabic. Leave it out and the direction comes from the language's code
  (see below).
- The English side must match the template exactly. It is the key.
- `{}` marks where a value goes (a name, a number). Keep every `{}`. To put
  them in a different order, write `{0}`, `{1}` and so on, counting the
  English ones from zero.
- Inside quotes, `\n` is a new line, `\"` is a quote and `\\` is a
  backslash. Nothing else may follow a backslash.
- A text you leave empty stays in English. So does one whose `{}` do not
  match the English, so a mistake in a file cannot garble the app.
- A file is at most 1 MiB and 8,192 texts; one text is at most 4,096 bytes.

## Counting

A text with a count in it, such as `"{} members"`, takes one form for each
form your language uses, separated by ` || `, in the order of its plural
rule. Name the rule in the `plural` heading:

| Rule | Forms, in order | Languages |
|---|---|---|
| `one-other` (default) | 1; everything else | English, Spanish, German, Italian, Dutch, Swedish… |
| `none` | one form for every number | Japanese, Chinese, Korean, Vietnamese, Thai… |
| `zero-one` | 0 and 1; everything else | French, Brazilian Portuguese, Hindi, Bengali |
| `slavic` | 1, 21, 31…; 2–4, 22–24…; everything else | Russian, Ukrainian, Belarusian, Serbian, Croatian |
| `polish` | 1; 2–4, 22–24…; everything else | Polish |
| `czech` | 1; 2–4; everything else | Czech, Slovak |
| `arabic` | 0; 1; 2; 3–10; 11–99; everything else (by the last two digits) | Arabic |

```
plural = "slavic"
"{} members" = "{} участник || {} участника || {} участников"
```

A form must keep the `{}`. A text that is not a count is written as one form
as usual.

A file that breaks these rules is not used, and FreeSpeak says why.

## Scripts the shipped fonts do not cover

FreeSpeak's own fonts (Remedy Sans UI, Remedy Sans, AhmiPrint and Ahmi Pixel) draw Latin
with every European accent, Greek and Cyrillic. For another script, put a
font file next to the language file and name it in a heading:

```
font = "NotoSansJP-Regular.ttf"
```

The name must be a plain file name in the same `langs` folder, and the file
at most 32 MiB. It is used after the shipped fonts, for the characters they
lack. Use a font you have the right to use; FreeSpeak does not ship or check
it.

## Right-to-left languages

A language written right to left (Arabic, Hebrew, Persian, Urdu and others)
lays the whole window out mirrored: the rail on the right, text and rows
starting at the right edge. FreeSpeak knows these languages by their code
(`ar`, `he`, `fa`, `ur`, a code with `-Arab` or `-Hebr`, and so on). A file
can also say it outright:

```
direction = "rtl"
```

`direction = "ltr"` keeps a language left to right whatever its code.

## What is not translated yet

These are known gaps, not hidden ones.

- **Scripts the shipped fonts lack.** Chinese, Japanese, Hindi, Bengali
  and Arabic are drawn with a system font that has them, or with a font
  beside the language file (see above).
- **Errors from the system.** An error from the engine (the network, the
  host, files, encryption) is shown as a translated kind and what happened,
  and what happened is translated too, with any value in it (a path, a
  number) kept as it is. An error the engine only passes on, from Windows,
  Linux or the graphics driver, stays as the system wrote it.
- **The installer** speaks English and Spanish, picked from the system's
  language; its own few lines are in `[CustomMessages]` in
  `pack/freespeak.iss`, and Inno Setup supplies the rest of the wizard. A
  language added as a file in the `langs` folder does not reach it.
- **Text other people write**: messages, node names, bot output.

## Keeping the list complete

The English text in the code is the key: `t("Send")` shows the translation
of "Send", and `tf!("Watch {}", name)` does the same with a value. A test
reads the source, collects every such text, and fails when
`lang/template.flang` does not list exactly those. To update the template
after adding or changing a text:

```bash
FREESPEAK_WRITE_LANG_TEMPLATE=1 cargo test -p freespeak-cli --lib the_template_lists
```

A second test checks every file in `lang/`: it must parse, list every text
of the template and nothing else, leave none empty, keep exactly the `{}`
of the English (or number them all to reorder), name the plural rule its
language uses, and give every counted text all of that rule's forms. So a
renamed text, or a new one, shows up as a failure in every language instead
of a silently missing translation:

```bash
cargo test -p freespeak-cli --lib every_language_file
```
