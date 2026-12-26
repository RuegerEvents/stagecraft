//! The command registry: name, kind, JSON schema of the arguments, and the function.

use std::collections::HashMap;
use std::sync::OnceLock;

use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::engine::Ctx;

pub type CmdResult = Result<Value, CmdError>;

/// How the engine treats a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Reads only. Never touches history.
    Query,
    /// Changes the document. One undo step; rolled back on error.
    Edit,
    /// Works on the engine itself: undo, files, selection, batch.
    Meta,
}

#[derive(Clone, Debug, Serialize, thiserror::Error)]
#[error("{code}: {message}")]
pub struct CmdError {
    pub code: &'static str,
    pub message: String,
}

impl CmdError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
    pub fn unknown_command(name: &str) -> Self {
        Self::new("unknown_command", format!("no command named `{name}`"))
    }
    pub fn invalid_args(message: impl Into<String>) -> Self {
        Self::new("invalid_args", message)
    }
    pub fn not_found(what: &str, id: impl std::fmt::Display) -> Self {
        Self::new("not_found", format!("{what} {id} does not exist"))
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid", message)
    }
    pub fn io(message: impl Into<String>) -> Self {
        Self::new("io", message)
    }
}

type RunFn = Box<dyn Fn(&mut Ctx, Value) -> CmdResult + Send + Sync>;

pub struct Entry {
    pub name: &'static str,
    pub kind: Kind,
    pub summary: &'static str,
    schema: fn() -> Value,
    run: RunFn,
}

impl Entry {
    pub fn schema(&self) -> Value {
        (self.schema)()
    }
    pub(crate) fn run(&self, ctx: &mut Ctx, args: Value) -> CmdResult {
        (self.run)(ctx, args)
    }
    pub fn info(&self) -> CommandInfo {
        CommandInfo { name: self.name, kind: self.kind, summary: self.summary }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct CommandInfo {
    pub name: &'static str,
    pub kind: Kind,
    pub summary: &'static str,
}

#[derive(Default)]
pub struct Registry {
    entries: Vec<Entry>,
    by_name: HashMap<&'static str, usize>,
}

pub(crate) fn schema_of<A: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(A)).expect("schema serialises")
}

impl Registry {
    /// Register a command. `A`'s doc comments become the schema descriptions, so write
    /// them for an AI reading the schema.
    pub fn add<A>(&mut self, name: &'static str, kind: Kind, summary: &'static str, f: fn(&mut Ctx, A) -> CmdResult)
    where
        A: DeserializeOwned + JsonSchema + 'static,
    {
        assert!(!self.by_name.contains_key(name), "command `{name}` registered twice");
        let schema = OnceLock::new();
        let run: RunFn = Box::new(move |ctx, args| {
            let args = if args.is_null() { Value::Object(Default::default()) } else { args };
            check_fields(name, schema.get_or_init(schema_of::<A>), &args)?;
            let a: A = serde_json::from_value(args).map_err(|e| CmdError::invalid_args(format!("{name}: {e}")))?;
            f(ctx, a)
        });
        self.by_name.insert(name, self.entries.len());
        self.entries.push(Entry { name, kind, summary, schema: schema_of::<A>, run });
    }

    pub fn get(&self, name: &str) -> Option<&Entry> {
        self.by_name.get(name).map(|&i| &self.entries[i])
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn list(&self) -> Vec<CommandInfo> {
        let mut v: Vec<_> = self.entries.iter().map(Entry::info).collect();
        v.sort_by_key(|c| c.name);
        v
    }
}

/// Refuse arguments the schema does not know, so a typo or a field from another
/// command (`at` for `note.update`) is an error instead of being ignored. Walks
/// nested objects and arrays through `$ref`, `allOf`/`anyOf`/`oneOf` (flattened
/// structs, options, enums). Objects whose schema allows extra properties (maps) or
/// names none are not checked. Serde aliases count when the field's schema lists
/// them under `x-aliases`.
pub fn check_fields(command: &str, schema: &Value, args: &Value) -> Result<(), CmdError> {
    let defs = schema.get("$defs");
    let mut path = String::new();
    walk(defs, schema, args, &mut path).map_err(|m| CmdError::invalid_args(format!("{command}: {m}")))
}

/// Follow a local `$ref` into `$defs`.
fn resolve<'a>(defs: Option<&'a Value>, s: &'a Value) -> &'a Value {
    let mut s = s;
    for _ in 0..16 {
        match s.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/$defs/")) {
            Some(name) => match defs.and_then(|d| d.get(name)) {
                Some(next) => s = next,
                None => break,
            },
            None => break,
        }
    }
    s
}

/// Every schema an object value may be checked against: `s` and its
/// `allOf`/`anyOf`/`oneOf` branches, resolved.
fn branches<'a>(defs: Option<&'a Value>, s: &'a Value, out: &mut Vec<&'a Value>) {
    let s = resolve(defs, s);
    out.push(s);
    for key in ["allOf", "anyOf", "oneOf"] {
        if let Some(list) = s.get(key).and_then(Value::as_array) {
            for b in list {
                branches(defs, b, out);
            }
        }
    }
}

fn walk(defs: Option<&Value>, schema: &Value, v: &Value, path: &mut String) -> Result<(), String> {
    let mut all = Vec::new();
    branches(defs, schema, &mut all);
    match v {
        Value::Object(map) => {
            let props: Vec<&serde_json::Map<String, Value>> =
                all.iter().filter_map(|b| b.get("properties").and_then(Value::as_object)).collect();
            // A map (`additionalProperties` with a schema or true) takes any key.
            let open =
                all.iter().any(|b| matches!(b.get("additionalProperties"), Some(Value::Object(_) | Value::Bool(true))));
            if props.is_empty() || open {
                return Ok(());
            }
            for (key, value) in map {
                let field = props.iter().find_map(|p| {
                    p.get(key).or_else(|| {
                        p.values().find(|f| {
                            f.get("x-aliases").and_then(Value::as_array).is_some_and(|a| a.iter().any(|x| x == key))
                        })
                    })
                });
                let Some(field) = field else {
                    let mut known: Vec<&str> = props.iter().flat_map(|p| p.keys().map(String::as_str)).collect();
                    known.sort_unstable();
                    known.dedup();
                    let place = if path.is_empty() { String::new() } else { format!(" in `{path}`") };
                    return Err(format!("unknown argument `{key}`{place}; allowed: {}", known.join(", ")));
                };
                let len = path.len();
                if !path.is_empty() {
                    path.push('.');
                }
                path.push_str(key);
                walk(defs, field, value, path)?;
                path.truncate(len);
            }
            Ok(())
        }
        Value::Array(items) => {
            let Some(item) = all.iter().find_map(|b| b.get("items").filter(|i| i.is_object())) else {
                return Ok(());
            };
            for (i, value) in items.iter().enumerate() {
                let len = path.len();
                path.push_str(&format!("[{i}]"));
                walk(defs, item, value, path)?;
                path.truncate(len);
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The one registry with every command.
pub fn registry() -> &'static Registry {
    static REG: OnceLock<Registry> = OnceLock::new();
    REG.get_or_init(|| {
        let mut r = Registry::default();
        crate::commands::register(&mut r);
        r
    })
}
