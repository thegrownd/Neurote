use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use neuroute_agent::client::TurnMetadata;
use neuroute_agent::tools::{ToolExecutionResult, ToolPreview, ToolRiskLevel};
use neuroute_agent::{AgentCallbacks, AgentConfig, AgentLoop, ApprovalDecision, ApprovalMode};
use neuroute_core::chat::TokenUsage;

/// NEUROUTE Local AI Agent CLI (`RFC-001`).
///
/// Menghubungkan terminal lokal Anda ke AI provider di NEUROUTE Gateway dengan dukungan
/// Tool Calling aman (sandbox workspace + persetujuan [y/N] sebelum mengubah file/shell).
#[derive(Debug, Parser)]
#[command(
    name = "neuroute-cli",
    version,
    about = "NEUROUTE Local AI Agent — Kendalikan workspace lokal secara aman melalui NEUROUTE Gateway"
)]
struct CliArgs {
    /// Alamat base URL NEUROUTE Gateway (server atau Desktop).
    #[arg(
        short = 'u',
        long,
        env = "NEUROUTE_URL",
        default_value = "http://127.0.0.1:8080"
    )]
    gateway_url: String,

    /// Virtual API Key NEUROUTE (nrk_...). Opsional pada mode lokal/Desktop tanpa kewajiban key.
    #[arg(short = 'k', long, env = "NEUROUTE_API_KEY")]
    api_key: Option<String>,

    /// Nama model target yang mendukung Tool Calling (kosongkan untuk deteksi otomatis dari /v1/models).
    #[arg(short = 'm', long, env = "NEUROUTE_MODEL")]
    model: Option<String>,

    /// Nama Routing Policy opsional (dikirim via header x-neuroute-policy).
    #[arg(short = 'p', long, env = "NEUROUTE_POLICY")]
    policy: Option<String>,

    /// Direktori workspace yang diizinkan diakses oleh agent (batas sandbox).
    #[arg(short = 'w', long, env = "NEUROUTE_WORKSPACE", default_value = ".")]
    workspace: PathBuf,

    /// Kebijakan persetujuan aksi lokal: ask | auto-read-only | auto-all.
    #[arg(
        short = 'a',
        long,
        env = "NEUROUTE_APPROVAL",
        default_value = "auto-read-only"
    )]
    approval: String,

    /// Batas maksimum langkah tool dalam satu giliran prompt.
    #[arg(long, default_value_t = 15)]
    max_steps: usize,

    /// Timeout default (detik) untuk eksekusi tool run_command.
    #[arg(long, default_value_t = 30)]
    timeout: u64,

    /// Prompt tunggal. Jika dikosongkan, masuk ke mode chat interaktif (REPL).
    #[arg(trailing_var_arg = true)]
    prompt: Vec<String>,
}

#[derive(Debug, Default)]
struct TerminalCallbacks;

impl AgentCallbacks for TerminalCallbacks {
    fn on_thinking(&mut self, step: usize, max_steps: usize) {
        eprintln!("[Langkah {step}/{max_steps}] Menghubungi NEUROUTE...");
    }

    fn on_turn_metadata(&mut self, meta: &TurnMetadata, _usage: Option<&TokenUsage>) {
        if let (Some(provider), Some(model)) = (&meta.provider, &meta.model) {
            let sub_note = if meta.model_substituted {
                " (fallback)"
            } else {
                ""
            };
            eprintln!("  -> rute: {provider} / {model}{sub_note}");
        }
    }

    fn request_approval(&mut self, preview: &ToolPreview) -> ApprovalDecision {
        let risk_label = match preview.risk {
            ToolRiskLevel::ReadOnly => "BACA",
            ToolRiskLevel::SensitiveRead => "BACA FILE SENSITIF",
            ToolRiskLevel::WriteFile => "UBAH FILE",
            ToolRiskLevel::RunCommand => "PERINTAH TERMINAL",
        };

        eprintln!();
        eprintln!("============================================================");
        eprintln!(
            "  KONFIRMASI KEAMANAN [{risk_label}] — tool: {}",
            preview.tool_name
        );
        eprintln!("  Aksi   : {}", preview.summary);
        eprintln!("  Target : {}", preview.target);
        if let Some(ref details) = preview.details {
            eprintln!("  Detail :");
            for line in details.lines().take(12) {
                eprintln!("    {line}");
            }
        }
        eprintln!("============================================================");
        eprint!("Izinkan aksi ini dijalankan? [y/N]: ");
        let _ = io::stderr().flush();

        let mut input = String::new();
        match io::stdin().read_line(&mut input) {
            Ok(0) => ApprovalDecision::Deny(Some("Input terminal ditutup (EOF).".to_owned())),
            Ok(_) => {
                let answer = input.trim().to_ascii_lowercase();
                if matches!(answer.as_str(), "y" | "yes" | "ya") {
                    ApprovalDecision::Approve
                } else {
                    ApprovalDecision::Deny(None)
                }
            }
            Err(_) => ApprovalDecision::Deny(Some("Gagal membaca konfirmasi terminal.".to_owned())),
        }
    }

    fn on_tool_start(&mut self, preview: &ToolPreview, auto_approved: bool) {
        let mode = if auto_approved { "auto" } else { "disetujui" };
        eprintln!(
            "  [tool:{mode}] {} -> {}",
            preview.tool_name, preview.summary
        );
    }

    fn on_tool_finish(&mut self, preview: &ToolPreview, result: &ToolExecutionResult) {
        let status = if result.is_error {
            "GAGAL/DITOLAK"
        } else {
            "OK"
        };
        let first_line = result
            .output
            .lines()
            .next()
            .unwrap_or("(tanpa output)")
            .chars()
            .take(120)
            .collect::<String>();
        eprintln!("  [hasil:{status}] {} -> {first_line}", preview.tool_name);
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = CliArgs::parse();

    let approval_mode = match ApprovalMode::parse(&args.approval) {
        Ok(m) => m,
        Err(err) => {
            eprintln!("Error: {err}");
            return ExitCode::from(2);
        }
    };

    let mut config = AgentConfig {
        gateway_url: args.gateway_url.clone(),
        api_key: args.api_key.clone(),
        model: args.model.clone().unwrap_or_default(),
        routing_policy: args.policy.clone(),
        workspace_root: args.workspace.clone(),
        approval_mode,
        max_steps: args.max_steps,
        command_timeout_secs: args.timeout,
        ..AgentConfig::default()
    };

    let mut agent = match AgentLoop::new(config.clone()) {
        Ok(a) => a,
        Err(err) => {
            eprintln!("Error: {err}");
            return ExitCode::from(2);
        }
    };

    // Auto-select first available model from NEUROUTE if --model was not supplied.
    if config.model.trim().is_empty() {
        match agent.list_models().await {
            Ok(models) if !models.is_empty() => {
                let first = models[0].clone();
                eprintln!(
                    "[info] --model tidak diisi; menggunakan model aktif pertama dari NEUROUTE: '{first}'"
                );
                config.model.clone_from(&first);
                agent.set_model(first);
            }
            Ok(_) => {
                eprintln!(
                    "Peringatan: Belum ada model aktif di NEUROUTE Gateway ({}).\n\
                     Tambahkan provider & model (dengan tool_calling = Supported) di NEUROUTE Dashboard terlebih dahulu.",
                    args.gateway_url
                );
                if !args.prompt.is_empty() {
                    return ExitCode::from(1);
                }
            }
            Err(err) => {
                eprintln!(
                    "Gagal mengambil daftar model dari {}:\n{err}\n\
                     Pastikan neuroute-server atau NEUROUTE Desktop sedang berjalan.",
                    args.gateway_url
                );
                if !args.prompt.is_empty() {
                    return ExitCode::from(1);
                }
            }
        }
    }

    if approval_mode == ApprovalMode::AutoAll {
        eprintln!(
            "PERINGATAN: Mode --approval auto-all aktif! Agent akan mengeksekusi penulisan file & perintah terminal tanpa konfirmasi [y/N]."
        );
    }

    // Single-prompt mode: execute once and exit.
    if !args.prompt.is_empty() {
        let single_prompt = args.prompt.join(" ");
        return run_single_turn(&mut agent, &single_prompt).await;
    }

    // Interactive REPL mode.
    run_repl(&mut agent, &args.gateway_url).await
}

async fn run_single_turn(agent: &mut AgentLoop, prompt: &str) -> ExitCode {
    let mut callbacks = TerminalCallbacks;
    match agent.run_prompt(prompt, &mut callbacks).await {
        Ok(summary) => {
            println!();
            println!("{}", summary.final_answer);
            print_turn_footer(&summary);
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("\nError: {err}");
            ExitCode::from(1)
        }
    }
}

async fn run_repl(agent: &mut AgentLoop, gateway_url: &str) -> ExitCode {
    println!("============================================================");
    println!(
        "  NEUROUTE Local AI Agent CLI v{}",
        env!("CARGO_PKG_VERSION")
    );
    println!("  Gateway   : {gateway_url}");
    println!(
        "  Model     : {}",
        if agent.model().is_empty() {
            "(belum dipilih — gunakan /models lalu /model <id>)"
        } else {
            agent.model()
        }
    );
    println!("  Workspace : {}", agent.workspace_display());
    println!("  Approval  : {}", agent.approval_mode().as_str());
    println!("  Ketik /help untuk perintah, atau /exit untuk keluar.");
    println!("============================================================");

    let mut line = String::new();
    let mut callbacks = TerminalCallbacks;

    loop {
        print!("\nneuroute> ");
        let _ = io::stdout().flush();

        line.clear();
        match io::stdin().read_line(&mut line) {
            Ok(0) => {
                println!("\nSampai jumpa!");
                return ExitCode::SUCCESS;
            }
            Ok(_) => {}
            Err(err) => {
                eprintln!("Gagal membaca input terminal: {err}");
                return ExitCode::from(1);
            }
        }

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Some(cmd) = trimmed.strip_prefix('/') {
            if handle_slash_command(agent, cmd.trim()).await {
                println!("Sampai jumpa!");
                return ExitCode::SUCCESS;
            }
            continue;
        }

        match agent.run_prompt(trimmed, &mut callbacks).await {
            Ok(summary) => {
                println!();
                println!("{}", summary.final_answer);
                print_turn_footer(&summary);
            }
            Err(err) => {
                eprintln!("\nError: {err}");
            }
        }
    }
}

async fn handle_slash_command(agent: &mut AgentLoop, cmd: &str) -> bool {
    let mut parts = cmd.splitn(2, char::is_whitespace);
    let verb = parts.next().unwrap_or("").to_ascii_lowercase();
    let arg = parts.next().map(str::trim).unwrap_or("");

    match verb.as_str() {
        "exit" | "quit" | "q" => return true,
        "help" | "h" => {
            println!("Perintah yang tersedia:");
            println!("  /models                        Lihat model aktif di NEUROUTE Gateway");
            println!("  /model <model_id>              Ganti model aktif");
            println!("  /approval <ask|auto-read-only|auto-all>  Ubah mode konfirmasi");
            println!("  /workspace                     Lihat batas folder workspace");
            println!("  /clear                         Bersihkan riwayat percakapan di memori");
            println!("  /exit                          Keluar dari NEUROUTE CLI");
        }
        "models" => match agent.list_models().await {
            Ok(models) if models.is_empty() => {
                println!("Belum ada model terdaftar di NEUROUTE Gateway.");
            }
            Ok(models) => {
                println!("Model aktif di NEUROUTE ({}):", models.len());
                for m in models {
                    let marker = if m == agent.model() { " *" } else { "" };
                    println!("  - {m}{marker}");
                }
            }
            Err(err) => eprintln!("Gagal mengambil daftar model: {err}"),
        },
        "model" => {
            if arg.is_empty() {
                println!("Model aktif saat ini: {}", agent.model());
            } else {
                agent.set_model(arg);
                println!("Model aktif diubah ke: {}", agent.model());
            }
        }
        "approval" => {
            if arg.is_empty() {
                println!("Mode approval saat ini: {}", agent.approval_mode().as_str());
            } else {
                match ApprovalMode::parse(arg) {
                    Ok(mode) => {
                        agent.set_approval_mode(mode);
                        println!("Mode approval diubah ke: {}", mode.as_str());
                    }
                    Err(err) => eprintln!("{err}"),
                }
            }
        }
        "workspace" => {
            println!("Workspace aktif (sandbox): {}", agent.workspace_display());
        }
        "clear" => {
            agent.reset_history();
            println!("Riwayat percakapan di memori telah dibersihkan.");
        }
        other => {
            eprintln!("Perintah '/{other}' tidak dikenal. Ketik /help untuk bantuan.");
        }
    }

    false
}

fn print_turn_footer(summary: &neuroute_agent::AgentRunSummary) {
    let mut parts = vec![format!("langkah={}", summary.steps_used)];
    if summary.tool_calls_executed > 0 {
        parts.push(format!("tool_dijalankan={}", summary.tool_calls_executed));
    }
    if summary.tool_calls_denied > 0 {
        parts.push(format!("tool_ditolak={}", summary.tool_calls_denied));
    }
    if let Some(ref model) = summary.last_metadata.model {
        parts.push(format!("model={model}"));
    }
    if let Some(ref usage) = summary.reported_usage {
        parts.push(format!("token={}", usage.total_tokens));
    }
    eprintln!("\n[{}]", parts.join(" | "));
}
