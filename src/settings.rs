use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Map, Value};

/// One thing an administrator can set on a plugin, shown as a field on its settings form.
#[derive(Debug, Clone, Serialize)]
pub struct Setting {
    key: &'static str,
    label: &'static str,
    help: Option<&'static str>,
    #[serde(flatten)]
    kind: SettingKind,
    default: Value,
    required: bool,
    /// The most characters a text may hold.
    max: Option<usize>,
}

/// How a setting is entered.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SettingKind {
    Text,
    Textarea,
    Url,
    Toggle,
    Select { options: Vec<Choice> },
}

/// One option of a [`SettingKind::Select`].
#[derive(Debug, Clone, Serialize)]
pub struct Choice {
    pub value: &'static str,
    pub label: &'static str,
}

impl Setting {
    fn new(key: &'static str, label: &'static str, kind: SettingKind, default: Value) -> Self {
        Self {
            key,
            label,
            help: None,
            kind,
            default,
            required: false,
            max: None,
        }
    }

    /// A line of text.
    pub fn text(key: &'static str, label: &'static str) -> Self {
        Self::new(key, label, SettingKind::Text, Value::from(""))
    }

    /// Text that may run over several lines.
    pub fn textarea(key: &'static str, label: &'static str) -> Self {
        Self::new(key, label, SettingKind::Textarea, Value::from(""))
    }

    /// A web address starting with `https://` or `http://`.
    pub fn url(key: &'static str, label: &'static str) -> Self {
        Self::new(key, label, SettingKind::Url, Value::from(""))
    }

    /// An on or off switch, off unless given a [`default`](Self::default).
    pub fn toggle(key: &'static str, label: &'static str) -> Self {
        Self::new(key, label, SettingKind::Toggle, Value::from(false))
    }

    /// One of `options`, given as `(value, label)` pairs; the first is the default.
    pub fn select(key: &'static str, label: &'static str, options: &[(&'static str, &'static str)]) -> Self {
        let options: Vec<Choice> = options.iter().map(|&(value, label)| Choice { value, label }).collect();
        let default = options
            .first()
            .map_or(Value::from(""), |choice| Value::from(choice.value));
        Self::new(key, label, SettingKind::Select { options }, default)
    }

    /// A hint under the field.
    pub fn help(mut self, help: &'static str) -> Self {
        self.help = Some(help);
        self
    }

    /// The value before an administrator changes it.
    pub fn default(mut self, value: impl Into<Value>) -> Self {
        self.default = value.into();
        self
    }

    /// Refuses an empty value.
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// Refuses text longer than `max` characters.
    pub fn max_length(mut self, max: usize) -> Self {
        self.max = Some(max);
        self
    }

    pub fn key(&self) -> &'static str {
        self.key
    }

    /// Reads a submitted value, or says what's wrong with it.
    fn accept(&self, value: Option<&Value>) -> Result<Value, &'static str> {
        if let SettingKind::Toggle = self.kind {
            return Ok(Value::from(match value {
                Some(Value::Bool(on)) => *on,
                Some(Value::String(text)) => matches!(text.as_str(), "true" | "1" | "on"),
                Some(Value::Number(number)) => number.as_i64() == Some(1),
                _ => false,
            }));
        }

        let text = match value {
            Some(Value::String(text)) => text.trim().to_owned(),
            Some(Value::Number(number)) => number.to_string(),
            _ => String::new(),
        };
        if text.is_empty() {
            return if self.required {
                Err("Fill this in.")
            } else {
                Ok(Value::from(""))
            };
        }
        if self.max.is_some_and(|max| text.chars().count() > max) {
            return Err("This is too long.");
        }

        match &self.kind {
            SettingKind::Url if !is_web_address(&text) => Err("Enter an address that starts with https://."),
            SettingKind::Select { options } if !options.iter().any(|choice| choice.value == text) => {
                Err("Pick one of the options.")
            }
            _ => Ok(Value::from(text)),
        }
    }

    /// A stored value that still fits the setting, or its default.
    fn restore(&self, value: Option<&Value>) -> Value {
        let fits = match (&self.kind, value) {
            (SettingKind::Toggle, Some(Value::Bool(_))) => true,
            (SettingKind::Select { options }, Some(Value::String(text))) => {
                options.iter().any(|choice| choice.value == text)
            }
            (SettingKind::Toggle | SettingKind::Select { .. }, _) => false,
            (_, Some(Value::String(_))) => true,
            _ => false,
        };

        match value {
            Some(value) if fits => value.clone(),
            _ => self.default.clone(),
        }
    }
}

fn is_web_address(text: &str) -> bool {
    let rest = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://"));
    rest.is_some_and(|rest| !rest.is_empty() && !rest.chars().any(char::is_whitespace))
}

/// A plugin's settings as it runs with them: what the administrator saved, with defaults for the rest.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(transparent)]
pub struct Settings(Map<String, Value>);

impl Settings {
    /// The saved values that still fit `schema`, and defaults for the others.
    pub(crate) fn resolve(schema: &[Setting], stored: &Map<String, Value>) -> Self {
        Self(
            schema
                .iter()
                .map(|setting| (setting.key.to_owned(), setting.restore(stored.get(setting.key))))
                .collect(),
        )
    }

    /// Checks submitted values against `schema`, keeping only the settings it names.
    pub(crate) fn validate(
        schema: &[Setting],
        input: &Map<String, Value>,
    ) -> Result<Self, BTreeMap<String, &'static str>> {
        let mut values = Map::new();
        let mut errors = BTreeMap::new();
        for setting in schema {
            match setting.accept(input.get(setting.key)) {
                Ok(value) => {
                    values.insert(setting.key.to_owned(), value);
                }
                Err(message) => {
                    errors.insert(setting.key.to_owned(), message);
                }
            }
        }

        if errors.is_empty() {
            Ok(Self(values))
        } else {
            Err(errors)
        }
    }

    pub(crate) fn into_map(self) -> Map<String, Value> {
        self.0
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    /// A text setting, or an empty string.
    pub fn text(&self, key: &str) -> &str {
        self.0.get(key).and_then(Value::as_str).unwrap_or_default()
    }

    /// A toggle, off when missing.
    pub fn flag(&self, key: &str) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or_default()
    }
}
