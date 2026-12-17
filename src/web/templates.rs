use crate::agent::narrator::signal_label;
use crate::config::{category_label, region_label, root, SYNTHETIC_BANNER};
use minijinja::{path_loader, Environment, Value};
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub const TOOLS: [&str; 5] = ["detect_emerging", "detect_untapped", "detect_seasonal", "rank_blue_ocean", "get_coverage"];

pub fn env() -> &'static Environment<'static> {
    static ENV: OnceLock<Environment<'static>> = OnceLock::new();
    ENV.get_or_init(|| {
        let mut env = Environment::new();
        env.set_loader(path_loader(root().join("web").join("templates")));
        env.set_unknown_method_callback(minijinja_contrib::pycompat::unknown_method_callback);
        env.add_global("banner", SYNTHETIC_BANNER);
        let labels: BTreeMap<&str, &str> = TOOLS.iter().map(|t| (*t, signal_label(t))).collect();
        env.add_global("signal_label", Value::from_serialize(&labels));
        env.add_function("region_label", |code: String| region_label(&code));
        env.add_function("category_label", |code: String| category_label(&code));
        env
    })
}

pub fn render(name: &str, ctx: &serde_json::Value) -> Result<String, minijinja::Error> {
    env().get_template(name)?.render(Value::from_serialize(ctx))
}
