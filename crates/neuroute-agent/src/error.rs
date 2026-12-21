use thiserror::Error;

/// Canonical error types produced by the NEUROUTE Local AI Agent engine.
#[derive(Debug, Error)]
pub enum AgentError {
    /// Invalid local configuration or workspace root.
    #[error("Konfigurasi agent tidak valid: {0}")]
    Config(String),

    /// Network or HTTP transport failure communicating with NEUROUTE Gateway.
    #[error("Gagal terhubung ke NEUROUTE Gateway: {0}")]
    GatewayTransport(String),

    /// Non-2xx error returned by NEUROUTE Gateway (mapped from canonical error envelope).
    #[error(
        "NEUROUTE Gateway mengembalikan error HTTP {status} ({code}): {message}{request_suffix}",
        code = code.as_deref().unwrap_or("UNKNOWN"),
        request_suffix = request_id
            .as_deref()
            .map(|id| format!(" [request_id: {id}]"))
            .unwrap_or_default()
    )]
    GatewayApi {
        status: u16,
        code: Option<String>,
        message: String,
        request_id: Option<String>,
    },

    /// Selected model does not declare or support Tool Calling (`FR-MOD-002`).
    #[error(
        "Model '{model}' belum mendukung Tool Calling ({detail}).\n\
         Solusi:\n\
         1. Di NEUROUTE Dashboard → menu Models, ubah capability 'tool_calling' menjadi 'Supported' jika model memang mendukung function calling.\n\
         2. Atau pilih model yang mendukung tools (misalnya: Gemini 2.5 Flash/Pro, Groq Llama-3.3/Qwen, DeepSeek, Claude, GPT-4o, atau Ollama qwen2.5-coder / llama3.1)."
    )]
    ToolCallingUnsupported { model: String, detail: String },

    /// Requested file path attempted to escape the configured workspace sandbox.
    #[error("Akses ditolak oleh sandbox workspace: {0}")]
    PathViolation(String),

    /// Agent exceeded maximum tool-calling iterations for a single prompt.
    #[error(
        "Agent mencapai batas maksimum {0} langkah tool dalam satu giliran. \
         Perjelas instruksi atau naikkan --max-steps bila diperlukan."
    )]
    MaxStepsExceeded(usize),

    /// Response payload from gateway was malformed or missing expected choices.
    #[error("Respons dari NEUROUTE Gateway tidak valid: {0}")]
    InvalidResponse(String),
}
