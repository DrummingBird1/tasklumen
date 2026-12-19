//! A sentence with the marks that the layout needs (`texts/en-verdicts.ftl`, at the top).

/// Stands for `<` in a name, so that a name cannot open a mark.
const LESS: char = '\u{E000}';
/// Around the name of an app.
const APP_BEGIN: char = '\u{E001}';
const APP_END: char = '\u{E002}';

/// The name of an app, ready to stand in a sentence.
pub(crate) fn app(name: &str) -> String {
    let name = name
        .replace(['\u{E000}', '\u{E001}', '\u{E002}'], "")
        .replace('<', &LESS.to_string());
    format!("{APP_BEGIN}{name}{APP_END}")
}

/// A sentence in paragraphs. The line breaks at the start of every paragraph but the first, so
/// that the phrase with the subject always begins a line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sentence {
    pub paragraphs: Vec<Vec<Span>>,
}

/// Text with the same marks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    /// The subject: it carries the lit line.
    pub lit: bool,
    /// The word for a resource: its page in Performance opens with a click.
    pub res: bool,
    /// The name of an app: weight 600, and it can be clicked.
    pub app: bool,
    /// A number that a title stresses: weight 600, nothing else.
    pub strong: bool,
}

impl Sentence {
    pub(crate) fn parse(text: &str) -> Self {
        let mut sentence = Self {
            paragraphs: vec![Vec::new()],
        };
        let mut marks = Span::default();
        let mut rest = text;
        while let Some(found) = rest.chars().next() {
            let tags = [
                ("<lit>", Tag::Lit(true)),
                ("</lit>", Tag::Lit(false)),
                ("<res>", Tag::Res(true)),
                ("</res>", Tag::Res(false)),
                ("<br/>", Tag::Break),
                ("<b>", Tag::Strong(true)),
                ("</b>", Tag::Strong(false)),
            ];
            if let Some((tag, what)) = tags.iter().find(|(tag, _)| rest.starts_with(tag)) {
                rest = &rest[tag.len()..];
                match what {
                    Tag::Lit(on) => marks.lit = *on,
                    Tag::Res(on) => marks.res = *on,
                    Tag::Break => sentence.paragraphs.push(Vec::new()),
                    Tag::Strong(on) => marks.strong = *on,
                }
                continue;
            }
            rest = &rest[found.len_utf8()..];
            match found {
                APP_BEGIN => marks.app = true,
                APP_END => marks.app = false,
                LESS => sentence.push('<', &marks),
                other => sentence.push(other, &marks),
            }
        }
        sentence.paragraphs.retain(|spans| !spans.is_empty());
        sentence
    }

    fn push(&mut self, letter: char, marks: &Span) {
        let Some(spans) = self.paragraphs.last_mut() else {
            return;
        };
        match spans.last_mut() {
            Some(last)
                if last.lit == marks.lit
                    && last.res == marks.res
                    && last.app == marks.app
                    && last.strong == marks.strong =>
            {
                last.text.push(letter);
            }
            _ => spans.push(Span {
                text: letter.to_string(),
                ..marks.clone()
            }),
        }
    }

    /// Without marks, for a tooltip, the screen reader or the command line.
    pub fn plain(&self) -> String {
        let paragraphs: Vec<String> = self
            .paragraphs
            .iter()
            .map(|spans| spans.iter().map(|span| span.text.as_str()).collect())
            .collect();
        paragraphs.join(" ")
    }

    /// The text of the subject. A headline has exactly one.
    pub fn lit(&self) -> String {
        self.paragraphs
            .iter()
            .flatten()
            .filter(|span| span.lit)
            .map(|span| span.text.as_str())
            .collect()
    }
}

enum Tag {
    Lit(bool),
    Res(bool),
    Break,
    Strong(bool),
}
