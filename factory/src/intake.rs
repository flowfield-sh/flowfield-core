//! The client sends bounded JSON data. Neither paths nor executable steps can
//! be supplied to the controller through an event.
use crate::model::{Plan, name};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::Path,
};

const LIMIT: usize = 32 * 1024;
pub const KEY: &str = "artifacts/event.json";
pub type Schema = BTreeMap<String, Field>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Field {
    String,
    Integer,
    Boolean,
    Strings,
}

impl Field {
    fn accepts(&self, v: &Value) -> bool {
        match self {
            Self::String => v.is_string(),
            Self::Integer => v.is_i64() || v.is_u64(),
            Self::Boolean => v.is_boolean(),
            Self::Strings => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
        }
    }
}

pub fn schema(plan: &Plan) -> Option<&Schema> {
    plan.steps.iter().find_map(|s| s.event.as_ref())
}

pub fn check(schema: &Schema) -> Result<()> {
    ensure!(
        (1..=64).contains(&schema.len()),
        "declare 1 to 64 event fields"
    );
    for key in schema.keys() {
        name(key)?
    }
    Ok(())
}

pub fn read(path: Option<&Path>) -> Result<Option<Value>> {
    let Some(path) = path else { return Ok(None) };
    let mut bytes = Vec::new();
    let input: Box<dyn Read> = if path == Path::new("-") {
        Box::new(io::stdin())
    } else {
        Box::new(File::open(path)?)
    };
    input.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= LIMIT, "event exceeds 32 KiB");
    let value: Value = serde_json::from_slice(&bytes).context("expected a JSON event")?;
    ensure!(value.is_object(), "event must be a JSON object");
    Ok(Some(value))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Input {
    pub hash: String,
    pub data: Value,
}

pub fn bind(plan: &Plan, data: Option<Value>) -> Result<Option<Input>> {
    let Some(fields) = schema(plan) else {
        ensure!(data.is_none(), "this recipe does not accept an event");
        return Ok(None);
    };
    let data = data.context("this recipe requires --event FILE")?;
    let bytes = serde_json::to_vec(&data)?;
    ensure!(bytes.len() <= LIMIT, "event exceeds 32 KiB");
    let object = data.as_object().context("event must be a JSON object")?;
    for (key, kind) in fields {
        ensure!(
            object.get(key).is_some_and(|v| kind.accepts(v)),
            "missing or invalid event field {key}"
        );
    }
    ensure!(object.len() == fields.len(), "unexpected event fields");
    Ok(Some(Input {
        hash: blake3::hash(&bytes).to_hex().to_string(),
        data,
    }))
}

pub fn verify(plan: &Plan, input: Option<&Input>) -> Result<()> {
    let saved = bind(plan, input.map(|i| i.data.clone()))?;
    ensure!(
        saved.as_ref().map(|i| &i.hash) == input.map(|i| &i.hash),
        "event content changed"
    );
    Ok(())
}
