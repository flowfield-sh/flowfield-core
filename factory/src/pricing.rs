//! Comparable standard API value, independent of a harness's own billing data.
use crate::{agent::Agent, model::Outcome};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::LazyLock};

#[derive(Deserialize)]
struct Catalog {
    version: String,
    models: HashMap<String, [f64; 3]>,
}
static PRICES: LazyLock<Catalog> = LazyLock::new(|| {
    serde_json::from_str(include_str!("prices.json")).expect("bundled model rates")
});

#[derive(Debug, Serialize)]
pub struct Estimate {
    pub usd: f64,
    model: String,
    source: &'static str,
    rates: &'static str,
}

pub fn estimate(agent: &Agent, outcome: &Outcome) -> Option<Estimate> {
    let models = outcome
        .session
        .as_ref()
        .map(|s| s.models.as_slice())
        .unwrap_or_default();
    let (name, source) = match models {
        [] => (agent.model.as_deref()?, "requested"),
        [s] => (s.as_str(), "reported"),
        _ => return None,
    };
    let u = outcome.usage.as_ref()?;
    price(name, source, u.input, u.cached?, u.output)
}

fn price(
    name: &str,
    source: &'static str,
    input: u64,
    cached: u64,
    output: u64,
) -> Option<Estimate> {
    let model = if name.starts_with("gpt-") {
        format!("openai/{name}")
    } else if name.starts_with("claude-") {
        format!("anthropic/{name}")
    } else {
        name.to_owned()
    };
    let model = model
        .strip_prefix("openai-codex/")
        .map(|m| format!("openai/{m}"))
        .unwrap_or(model);
    let mut key = model.as_str();
    if key.starts_with("anthropic/")
        && let Some((base, date)) = key.rsplit_once('-')
        && date.len() == 8
        && date.bytes().all(|b| b.is_ascii_digit())
    {
        key = base;
    }
    let [prompt, read, completion] = PRICES.models.get(key)?;
    let usd = (input.checked_sub(cached)? as f64 * prompt
        + cached as f64 * read
        + output as f64 * completion)
        / 1_000_000.;
    Some(Estimate {
        usd,
        model: key.to_string(),
        source,
        rates: &PRICES.version,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standard_cost_counts_cached_input_once() {
        let v = price("gpt-6.2-sol", "requested", 1_000_000, 500_000, 100_000).unwrap();
        assert_eq!(v.usd, 2.05);
        assert_eq!(
            price("openai/gpt-6.3-astra", "reported", 0, 0, 0)
                .unwrap()
                .usd,
            0.
        );
        assert!(price("gpt-6.3-astra", "reported", 10, 20, 0).is_none());
        assert!(price("unknown", "reported", 10, 0, 0).is_none());
    }
}
