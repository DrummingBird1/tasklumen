//! The texts of Tasklumen in every language, and how numbers look in them.
//!
//! The rest of the program knows a message only by its id. The text is made here, at the moment
//! when somebody reads it.
//!
//! For now there is English only. The other languages, and the marks that keep a name in its own
//! direction inside a sentence that runs from right to left, follow with Hebrew.

mod sentence;
mod units;

pub use sentence::{Sentence, Span};
pub use units::Units;

use fluent_bundle::{FluentArgs, FluentResource, FluentValue, concurrent::FluentBundle};
use tasklumen_core::model::Title;
use tasklumen_core::rules::{Arg, Args, VariantId};
use unic_langid::LanguageIdentifier;

const EN_VERDICTS: &str = include_str!("../texts/en-verdicts.ftl");
const EN_INTERFACE: &str = include_str!("../texts/en-interface.ftl");

/// Every text of one language.
pub struct Texts {
    bundle: FluentBundle<FluentResource>,
    units: Units,
}

impl Texts {
    /// The language of the texts, such as `en-US`.
    pub fn language(&self) -> String {
        self.bundle
            .locales
            .first()
            .map(ToString::to_string)
            .unwrap_or_default()
    }

    pub fn english() -> Self {
        let english: LanguageIdentifier = "en-US".parse().unwrap_or_default();
        let mut bundle = FluentBundle::new_concurrent(vec![english]);
        // The marks for names in a sentence from right to left come with Hebrew.
        bundle.set_use_isolating(false);
        for text in [EN_VERDICTS, EN_INTERFACE] {
            // A test makes sure that every file parses and that no name is there twice.
            let resource =
                FluentResource::try_new(text.to_owned()).unwrap_or_else(|(found, _)| found);
            let _ = bundle.add_resource(resource);
        }
        Self {
            bundle,
            units: Units::English,
        }
    }

    pub fn units(&self) -> Units {
        self.units
    }

    /// A text of the interface. `None`: there is no message with this id.
    pub fn text(&self, id: &str, args: &[(&str, Value)]) -> Option<String> {
        let mut values = FluentArgs::new();
        for (name, value) in args {
            values.set(*name, value.to_fluent());
        }
        self.format(id, &values)
    }

    /// What a rule says, with its marks.
    pub fn sentence(&self, variant: VariantId, args: &Args) -> Sentence {
        self.marked(variant.name(), args)
    }

    /// Any message with the values of a rule: a sentence, a reason, a note, a button. Without the
    /// message, its id, so that a missing text is seen and not hidden.
    pub fn marked(&self, id: &str, args: &Args) -> Sentence {
        self.marked_with(id, args, &[])
    }

    /// The same, with values that the page adds, such as the name of a network adapter.
    pub fn marked_with(&self, id: &str, args: &Args, more: &[(&str, Value)]) -> Sentence {
        let mut values = FluentArgs::new();
        for (name, value) in more {
            values.set(*name, value.to_fluent());
        }
        for (name, arg) in args.iter() {
            let value = match arg {
                Arg::App { title, .. } => Value::Text(sentence::app(&self.title(title))),
                other => self.value(other),
            };
            values.set(name.name(), value.to_fluent());
        }
        let text = self.format(id, &values).unwrap_or_else(|| id.to_owned());
        Sentence::parse(&text)
    }

    /// The name of a group, as people see it.
    pub fn title(&self, title: &Title) -> String {
        match title {
            Title::Name(name) | Title::ServiceHost(name) => name.to_string(),
            Title::SharedHost(count) => self
                .text(
                    "title-shared-host",
                    &[("count", Value::Number(f64::from(*count)))],
                )
                .unwrap_or_else(|| format!("Service host ({count})")),
            Title::VirtualMachines => self
                .text("title-virtual-machines", &[])
                .unwrap_or_else(|| "Virtual machines".to_owned()),
        }
    }

    /// One value as it is written in the language of the user: "4.1 GB", "Northwind Browser".
    pub fn arg(&self, arg: &Arg) -> String {
        match self.value(arg) {
            Value::Text(text) => text,
            Value::Number(number) => number.to_string(),
        }
    }

    fn value(&self, arg: &Arg) -> Value {
        let units = self.units;
        match arg {
            Arg::App { title, .. } => Value::Text(self.title(title)),
            Arg::Drive(letter) => Value::Text(format!("{letter}:")),
            Arg::Bytes(bytes) => Value::Text(units.bytes(*bytes)),
            Arg::Speed(speed) => Value::Text(units.speed(*speed)),
            Arg::Bits(bits) => Value::Text(units.bits(*bits)),
            Arg::Share(share) => Value::Text(units.share(share.get())),
            Arg::Latency(ms) => Value::Text(units.latency(*ms)),
            Arg::Count(count) => Value::Number(f64::from(*count)),
            Arg::Minutes(minutes) => Value::Number(f64::from(*minutes)),
            Arg::Hours(hours) => Value::Number(f64::from(*hours)),
        }
    }

    fn format(&self, id: &str, args: &FluentArgs<'_>) -> Option<String> {
        let message = self.bundle.get_message(id)?;
        let pattern = message.value()?;
        let mut errors = Vec::new();
        let text = self.bundle.format_pattern(pattern, Some(args), &mut errors);
        Some(text.into_owned())
    }
}

/// A value for a text: already formatted, or a number that decides between plural forms.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    Number(f64),
}

impl Value {
    fn to_fluent(&self) -> FluentValue<'static> {
        match self {
            Self::Text(text) => FluentValue::from(text.clone()),
            Self::Number(number) => FluentValue::from(*number),
        }
    }
}

#[cfg(test)]
mod tests;
