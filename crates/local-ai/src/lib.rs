//! Local AI for iwannaread (docs/phase2/local-ai.md): three ways to translate
//! with a model on this PC, one engine to the rest of the app.
//!
//! 1. iwannaread starts its own llama-server on a model file ([`server`]);
//! 2. an Ollama ([`detect::ollama`]);
//! 3. a server already running (llama-server, LM Studio, any OpenAI-style
//!    one: [`detect::probe`]).
//!
//! [`Manager`] holds the chosen way and where it stands; [`devices`] says
//! whether this PC can run a model itself; [`speed`] times a few lines.

pub mod detect;
pub mod devices;
pub mod files;
pub mod hf;
pub mod hf_auth;
pub mod hf_get;
pub mod http;
pub mod known;
pub mod manager;
pub mod runtime;
pub mod server;
pub mod speed;

pub use manager::{Manager, Notice, Phase, Status, Way, is_gguf};
pub use speed::{Flavour, Report};
