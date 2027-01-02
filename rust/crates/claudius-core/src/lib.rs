//! Claudius domain core — the Rust port of `lib/server/` (Node-only code in
//! the TS app). No HTTP here: the server crate and, later, the native UI
//! both link this directly.

// A print panics once its output is gone; log instead (`claudius_agent::lines`).
#![cfg_attr(not(test), deny(clippy::print_stdout, clippy::print_stderr))]

pub mod account_drift;
pub mod account_oauth;
pub mod account_pinning;
pub mod account_profile;
pub mod accounts;
pub mod active_cwd;
pub mod advisor;
pub mod agents;
pub mod api_connectivity;
pub mod asset_ingest;
pub mod asset_list;
pub mod asset_store;
pub mod atomic_write;
pub mod auto_memory;
pub mod auto_memory_enabled;
pub mod auto_mode_disabled;
pub mod background_agent_keepalive;
pub mod base_divergence;
pub mod bash_io;
pub mod bash_mode;
pub mod blocking;
pub mod caps;
mod chain_rules;
pub mod chat_data;
pub mod claude_config_dir;
pub mod claude_global_config;
pub mod claudemd;
pub mod collate;
pub mod commit_drafts;
pub mod commit_message;
pub mod community;
pub mod compacted_history;
pub mod config_file_problems;
pub mod cost_aggregate;
pub mod cost_overview;
pub mod cost_pricing;
pub mod cron;
pub mod cross_session;
pub mod customization_auto_fix;
pub mod customization_bootstrap;
pub mod customization_build;
pub mod customization_description;
pub mod customization_files;
pub mod customization_manifest;
pub mod customization_publish;
pub mod customization_revert;
pub mod customization_sync;
pub mod customizations;
pub mod customizations_startup;
pub mod customize_runtime;
pub mod customize_settings;
pub mod damaged_db;
pub mod dangerous_rm_deny;
pub mod db;
pub mod db_agents;
pub mod detectors;
pub mod docker;
pub mod doctor;
pub mod doctor_macos;
pub mod doctor_sandbox;
pub mod effort;
pub mod engine_env;
pub mod errno_hint;
pub mod events;
pub mod exec_file;
pub mod exit_signal;
pub mod extra_ca_certs;
pub mod extra_ca_env;
pub mod fast_mode;
pub mod feedback_refusal;
pub mod feedback_store;
pub mod feedback_survey;
pub mod fetch;
pub mod file_types;
pub mod files_preview;
pub mod fork;
pub mod fork_lineage;
pub mod fork_worktrees;
pub mod fs_list;
pub mod git;
pub mod git_stub;
pub mod hook_ask;
pub mod hooks;
pub mod host_env;
pub mod iana_tz;
pub mod image_size;
pub mod in_use;
mod js_case_table;
pub mod js_date;
pub mod js_string;
pub mod jsonl_lines;
pub mod jsonl_watch;
pub mod keybindings;
pub mod last_chat;
pub mod leftovers;
pub mod limits_store;
pub mod litellm_pricing;
pub mod log;
#[cfg(unix)]
pub mod login_path;
pub mod loop_keepalive;
pub mod loop_ticks_db;
pub mod managed_permission_policy;
pub mod managed_settings;
pub mod mcp_config;
pub mod mcp_delta;
pub mod mcp_notices;
pub mod model_id;
pub mod model_pricing_override;
pub mod model_recognition;
pub mod models;
pub mod node_fs;
/// Node's `path.posix`, in `claudius-agent` since R14z2b1 (the SDK's sandbox merge
/// needs it); re-exported so `claudius_core::node_path` keeps working.
pub use claudius_agent::node_path;
pub mod notification_bus;
pub mod notifications_db;
pub mod open_tabs;
pub mod output_styles;
pub mod outside_files;
pub mod paths;
pub mod peer_source;
pub mod permission_mode_record;
pub mod permission_rule_lint;
pub mod permission_symlink;
pub mod plugins;
pub mod pr_status;
pub mod preview_runtime;
pub mod preview_server;
pub mod process_group;
pub mod project_folders;
pub mod project_grants;
pub mod prompt_audit;
pub mod prompt_caching_env;
pub mod prompt_events;
pub mod queue_db;
#[doc(hidden)]
pub mod read_meter;
pub mod read_paths;
pub mod real_place;
pub mod reminders;
pub mod resumed_transcript;
pub mod reveal;
pub mod rules;
pub mod runtime_dir;
pub mod safe_path;
pub mod same_folder;
pub mod save_file;
pub mod save_guard;
pub mod schedule_form;
pub mod schedule_skip;
pub mod scheduler;
pub mod scheduler_lock;
pub mod scheduler_store;
pub mod sdk_cost_state;
pub mod session;
pub mod session_accounts;
pub mod session_consume;
pub mod session_file;
pub mod session_fork;
mod session_heads;
pub mod session_history;
pub mod session_locks;
pub mod session_loops;
pub mod session_manager;
pub mod session_notify;
pub mod session_recap;
pub mod session_search;
pub mod session_tasks_db;
pub mod session_titles;
pub mod sessions_all;
pub mod sessions_archived;
pub mod sessions_db;
pub mod sessions_list;
pub mod sessions_store;
pub mod settings;
pub mod settings_check;
pub mod settings_export;
pub mod settings_import;
pub mod settings_load_error;
pub mod settings_patch;
pub mod shell;
pub mod skill_names;
pub mod skills;
pub mod slash_commands;
pub mod spinner_tips;
pub mod splash_examples;
pub mod splash_fallback_name;
pub mod sql_text;
pub mod store_lock;
pub mod tcc_protected;
pub mod telemetry_env;
pub mod text_encoding;
pub mod thinking_replay;
pub mod tls_cert_hint;
pub mod todos;
pub mod transcript;
pub mod transcript_cache;
pub mod transcript_index;
pub mod trusted_cwd;
pub mod turn_failure;
pub mod ultrathink_keyword;
pub mod unread;
pub mod updater;
pub mod usage_behaviors;
pub mod usage_seed;
pub mod user_prompt;
pub mod user_rejected;
pub mod voice_language;
pub mod voice_stream;
pub mod voice_tls;
pub mod voice_ws;
pub mod workspace_carry;
pub mod workspace_files;
pub mod workspace_relocate;
pub mod workspace_roots;
pub mod workspace_start;
pub mod workspaces;
pub mod worktree_owner;
pub mod worktrees;
pub mod write_file_replacing;
pub mod yaml;

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// A JS `number` as JSON: integral values serialize as integers (`3`, not
/// `3.0`), matching `JSON.stringify`.
pub fn js_num(v: f64) -> serde_json::Value {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 9_007_199_254_740_992.0 {
        serde_json::Value::from(v as i64)
    } else if v.is_finite() {
        serde_json::Value::from(v)
    } else {
        serde_json::Value::Null
    }
}

/// Run `f`, which blocks, off the async workers. A panic in it goes on here.
pub async fn off_workers<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    match tokio::task::spawn_blocking(f).await {
        Ok(v) => v,
        Err(e) => match e.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            // The runtime is stopping.
            Err(_) => std::future::pending().await,
        },
    }
}

/// `/^[\w-]+$/` — the session-id shape every route checks.
pub fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Canonical UUID shape check (any version), as the TS `UUID_RE`.
pub fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}
