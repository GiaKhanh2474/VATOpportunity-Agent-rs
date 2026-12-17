# VATOpportunity Agent (Rust)

**Regional market-opportunity screening from aggregated VAT e-invoice data, with a bounded agent that plans, runs deterministic tools, verifies every number and hands a brief to a human reviewer.**

**Live demo (read-only, deterministic planner):** https://vatopportunity-rs.vercel.app

**Technical documentation (Vietnamese), comparing this Rust edition with the Python edition:** [docs/TAI_LIEU_KY_THUAT.md](docs/TAI_LIEU_KY_THUAT.md)

> SYNTHETIC DATA — DEMONSTRATION ONLY. Every region, category, firm and invoice in this repository is fictional. No real taxpayer data is used or needed.

This is the Rust edition of the Python prototype [GiaKhanh2474/VATOpportunity-Agent](https://github.com/GiaKhanh2474/VATOpportunity-Agent), and this repository continues that repository's history. It has the same analysis rules, agent states, web pages and local LLM (Ollama, `qwen2.5:1.5b`). The HTML templates, CSS and JavaScript are the Python app's files, rendered with MiniJinja. One binary, no Python runtime.

## Build

Requires Rust 1.95 or newer; `rust-toolchain.toml` pins 1.100.1, the version it was tested with.

```powershell
cargo build --release
.\target\release\vatopp generate --seed 42
```

`generate` writes `data/synthetic_vat_invoices.csv` (about 46,000 rows, 2023-01 to 2025-12), `data/truth_manifest.json` (22 labelled cases) and `data/dataset_manifest.json`. Running it again with the same seed gives the same SHA-256.

The Rust generator uses its own random number generator, so its dataset is not byte-identical to the Python one. The planted patterns and labels come from the same `data/scenarios.yaml`.

## Commands

| Command | What it does |
|---|---|
| `vatopp serve [--port 8501]` | Web app at http://127.0.0.1:8501 |
| `vatopp` | Same web app on `127.0.0.1:$PORT` (8501 when `PORT` is unset); this is how Vercel starts it |
| `vatopp ask "<question>" [--no-llm] [--json] [--report brief.html\|brief.docx]` | Run the agent once from the terminal |
| `vatopp bench [--llm] [--device gpu\|cpu]` | Detector P/R/F1 against the truth manifest and agent task, plan, adverse and fidelity scores; writes `eval/results/latest.{md,json}` |
| `vatopp llm-check` | Ollama status, hardware recommendation, GPU placement and one timed planner call |
| `vatopp qa [--file x.csv]` | Data-quality report for a CSV |
| `vatopp generate --seed N [--out DIR]` | Synthetic dataset with planted patterns |

## Local LLM

Nothing is sent to a cloud API. Install [Ollama](https://ollama.com) and pull the model:

```powershell
ollama pull qwen2.5:1.5b
```

`src/llm/hardware.rs` reads the CPU, RAM and `nvidia-smi` and picks a placement:

- **GPU** when free VRAM covers the model plus 0.3 GB headroom.
- **Hybrid** (Ollama splits layers between GPU and CPU) when it does not.
- **CPU** when there is no NVIDIA GPU. The client then sends `num_gpu: 0`.

`num_thread` is set to the number of physical cores and `num_batch` to 512 (256 on CPU). Output is constrained to a JSON schema with temperature 0 and seed 42. The model's plan is then grounded against the question: signals, regions and categories must be named in the question.

Without Ollama, or with `VATOPP_DISABLE_LLM=1`, the deterministic keyword planner runs and the app works the same.

## Settings

Put these in `.env` next to `Cargo.toml` or in the environment:

| Variable | Default | Meaning |
|---|---|---|
| `VATOPP_ADMIN_USER` | `admin` | Administrator user name |
| `VATOPP_ADMIN_PASSWORD` | empty | Choose your own; admin sign-in is off while empty |
| `VATOPP_OLLAMA_HOST` | `http://127.0.0.1:11434` | Ollama server |
| `VATOPP_LLM_MODEL` | `qwen2.5:1.5b` | Model tag |
| `VATOPP_LLM_DEVICE` | `auto` | `auto`, `gpu` or `cpu` |
| `VATOPP_OLLAMA_TIMEOUT` | `60` | Seconds per LLM call |
| `VATOPP_DISABLE_LLM` | unset | `1` turns the model off |
| `VATOPP_READONLY` | unset | `1` disables admin, imports and reviews |
| `VATOPP_STATE_DIR` | project folder | Where imported datasets, runs, reviews and the audit log are kept |

## Deploy on Vercel

The repository deploys as it is with Vercel's Rust runtime. Vercel detects `Cargo.toml` and `src/main.rs`, builds the release binary and runs it as one standalone server function. `vercel.json` bundles `config/`, `web/` and the dataset files with it.

When the `VERCEL` environment variable is present the app switches to public-demo mode:

- read-only: no admin sign-in, imports or reviews;
- the local LLM is off, so the agent uses the deterministic planner and text;
- runs are written to the function's temporary folder and kept only briefly;
- the session cookie is marked `Secure`.

Ollama cannot run inside a Vercel function, so the Thorough mode with `qwen2.5:1.5b` is for local use.

## Layout

```
src/
  generator.rs, data_io.rs, store.rs, gates.rs   data, validation, aggregates, privacy gates
  engines/                                       emerging, untapped, seasonal, blue_ocean, coverage
  agent/                                         guard, plan, planner, registry, verifier, narrator, orchestrator
  llm/                                           Ollama client and hardware probe
  web/                                           axum routes, sessions, views, MiniJinja templates
  report.rs                                      brief context and DOCX export
  eval.rs                                        benchmark
web/templates, web/static                        copied from the Python app
config/                                          metrics.yaml, taxonomy.yaml, llm.yaml
tests/                                           engines, data, agent and web tests
```

## Tests

```powershell
cargo test
```

The agent and web tests read `data/synthetic_vat_invoices.csv`, so run `generate --seed 42` first.
