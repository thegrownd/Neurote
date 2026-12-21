import { ApiRequestError } from "./api";

export interface FriendlyError {
  title: string;
  message: string;
  suggestion?: string;
  technicalCode?: string;
  requestId?: string;
}

function looksLikeUpstreamModelIssue(msg: string): boolean {
  const lower = msg.toLowerCase();
  return (
    lower.includes("no longer available") ||
    lower.includes("deprecated") ||
    lower.includes("update your code") ||
    lower.includes("not found on provider") ||
    lower.includes("models/") ||
    lower.includes("not supported for generatecontent") ||
    lower.includes("does not exist or you do not have access")
  );
}

function looksLikeBillingOrBalanceIssue(msg: string): boolean {
  const lower = msg.toLowerCase();
  return (
    lower.includes("insufficient balance") ||
    lower.includes("billing") ||
    lower.includes("payment") ||
    lower.includes("http 402") ||
    lower.includes("credit") ||
    lower.includes("quota exceeded")
  );
}

/**
 * Translates technical NEUROUTE gateway error codes into warm, clear Indonesian messages
 * suitable for everyday non-technical desktop users while ALWAYS preserving sanitized upstream
 * detail messages so actionable provider guidance (e.g. model deprecation or empty balance)
 * is never hidden.
 */
export function toFriendlyError(err: unknown): FriendlyError {
  if (err instanceof ApiRequestError) {
    const rawDetail = err.message?.trim() ?? "";

    switch (err.code) {
      case "UNAUTHORIZED":
        return {
          title: "Kunci Akses Ditolak",
          message:
            rawDetail ||
            "API Key atau sesi Anda tidak valid / sudah kedaluwarsa.",
          suggestion:
            "Periksa apakah API Key sudah disalin lengkap tanpa spasi tambahan, atau coba masuk ulang.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "FORBIDDEN":
        if (looksLikeBillingOrBalanceIssue(rawDetail)) {
          return {
            title: "Saldo / Kuota Penyedia AI Tidak Mencukupi",
            message: rawDetail,
            suggestion:
              "Periksa saldo atau kuota akun Anda di dashboard penyedia AI tersebut, atau pilih penyedia AI lain di menu Chat AI.",
            technicalCode: err.code,
            requestId: err.requestId,
          };
        }
        return {
          title: "Tidak Memiliki Izin",
          message:
            rawDetail ||
            "Akun atau kunci ini tidak diizinkan melakukan aksi tersebut.",
          suggestion:
            "Pastikan akun Anda memiliki peran Admin atau API Key penyedia Anda memiliki izin akses ke model tersebut.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "MODEL_NOT_FOUND":
        if (looksLikeUpstreamModelIssue(rawDetail)) {
          return {
            title: "Model Tidak Tersedia di Penyedia AI",
            message: rawDetail,
            suggestion:
              "Buka menu 'Pasang AI' → klik 'Cari Model Lain' pada penyedia ini untuk memilih model aktif terbaru (misalnya gemini-3.5-flash-lite atau gemini-flash-latest).",
            technicalCode: err.code,
            requestId: err.requestId,
          };
        }
        return {
          title: "Model AI Belum Terpasang",
          message:
            rawDetail ||
            "Model yang dipilih belum aktif atau belum terdaftar di NEUROUTE.",
          suggestion:
            "Buka menu 'Pasang AI' untuk memasang penyedia dan mengaktifkan model tersebut.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "MODEL_UNAVAILABLE":
      case "PROVIDER_UNAVAILABLE":
        return {
          title: "Layanan AI Sedang Tidak Tersedia",
          message:
            rawDetail ||
            "Penyedia AI tujuan sedang gangguan, dinonaktifkan, atau koneksi internet terputus.",
          suggestion:
            "Cek koneksi internet Anda atau aktifkan mode 'Anti Gangguan (Auto-Cadangan)' di menu Atur Pintar.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "PROVIDER_TIMEOUT":
        return {
          title: "Respon AI Terlalu Lama",
          message: rawDetail || "Server AI tidak membalas tepat waktu.",
          suggestion:
            "Coba kirim ulang pesan Anda atau pilih model yang lebih cepat seperti Flash / Mini.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "RATE_LIMITED":
        return {
          title: "Terlalu Banyak Permintaan",
          message:
            rawDetail ||
            "Batas permintaan per menit dari penyedia AI atau kunci Anda telah tercapai.",
          suggestion:
            "Tunggu sebentar (beberapa detik) lalu coba lagi, atau tambahkan AI cadangan di menu Atur Pintar.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "ROUTING_FAILED":
        return {
          title: "Tidak Ada AI yang Siap Melayani",
          message:
            rawDetail ||
            "NEUROUTE tidak menemukan penyedia AI yang sehat dan mendukung fitur pesan Anda.",
          suggestion:
            "Pastikan layanan AI aktif di 'Pasang AI' (jika sebelumnya baru gagal berulang, tunggu beberapa detik agar circuit breaker pulih, atau matikan Streaming SSE untuk model kustom).",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "INVALID_REQUEST":
        return {
          title: "Isian Belum Sesuai",
          message: rawDetail || "Permintaan tidak sesuai dengan format atau kapabilitas model.",
          suggestion:
            "Periksa kembali isian Anda (bila error menyebut streaming, matikan toggle Streaming SSE di panel kanan).",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "UPSTREAM_ERROR":
        return {
          title: "Penyedia AI Mengembalikan Error",
          message:
            rawDetail ||
            "Server penyedia AI mengembalikan respon error yang tidak terduga.",
          suggestion:
            "Periksa status akun/saldo di penyedia AI tersebut atau coba model lain.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "MAX_STEPS_EXCEEDED":
        return {
          title: "Batas Langkah Agen Tercapai",
          message:
            rawDetail ||
            "Agen lokal mencapai batas langkah maksimum untuk satu permintaan.",
          suggestion:
            "Perjelas perintah Anda menjadi langkah lebih kecil lalu coba kirim lagi.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "AGENT_ERROR":
        return {
          title: "Kendala Agen Lokal",
          message: rawDetail || "Gagal menjalankan aksi pada mesin lokal.",
          suggestion:
            "Pastikan folder kerja valid dan penyedia AI aktif lalu coba lagi.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      default:
        return {
          title: "Terjadi Kendala",
          message: rawDetail || "Permintaan belum bisa diproses saat ini.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
    }
  }

  if (err instanceof Error) {
    if (err.message.toLowerCase().includes("fetch")) {
      return {
        title: "Mesin NEUROUTE Tidak Terjangkau",
        message: "Aplikasi tidak dapat terhubung ke mesin NEUROUTE lokal.",
        suggestion:
          "Pastikan aplikasi NEUROUTE sedang berjalan dan tidak diblokir firewall lokal.",
      };
    }
    return {
      title: "Terjadi Kesalahan",
      message: err.message,
    };
  }

  return {
    title: "Terjadi Kesalahan",
    message: "Silakan coba lagi beberapa saat.",
  };
}
