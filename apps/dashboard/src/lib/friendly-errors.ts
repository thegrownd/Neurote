import { ApiRequestError } from "./api";

export interface FriendlyError {
  title: string;
  message: string;
  suggestion?: string;
  technicalCode?: string;
  requestId?: string;
}

/**
 * Translates technical NEUROUTE gateway error codes into warm, clear Indonesian messages
 * suitable for everyday non-technical desktop users while keeping technical codes inspectable.
 */
export function toFriendlyError(err: unknown): FriendlyError {
  if (err instanceof ApiRequestError) {
    switch (err.code) {
      case "UNAUTHORIZED":
        return {
          title: "Kunci Akses Ditolak",
          message:
            "API Key atau sesi Anda tidak valid / sudah kedaluwarsa.",
          suggestion:
            "Periksa apakah API Key sudah disalin lengkap tanpa spasi tambahan, atau coba masuk ulang.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "FORBIDDEN":
        return {
          title: "Tidak Memiliki Izin",
          message: "Akun atau kunci ini tidak diizinkan melakukan aksi tersebut.",
          suggestion:
            "Pastikan akun Anda memiliki peran Admin atau kunci virtual mencakup akses yang dibutuhkan.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "MODEL_NOT_FOUND":
        return {
          title: "Model AI Belum Terpasang",
          message: "Model yang dipilih belum aktif atau belum terdaftar di NEUROUTE.",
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
            "Penyedia AI tujuan sedang gangguan, dinonaktifkan, atau koneksi internet terputus.",
          suggestion:
            "Cek koneksi internet Anda atau aktifkan mode 'Anti Gangguan (Auto-Cadangan)' di menu Atur Pintar.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "PROVIDER_TIMEOUT":
        return {
          title: "Respon AI Terlalu Lama",
          message: "Server AI tidak membalas tepat waktu.",
          suggestion:
            "Coba kirim ulang pesan Anda atau pilih model yang lebih cepat seperti Flash / Mini.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "RATE_LIMITED":
        return {
          title: "Terlalu Banyak Permintaan",
          message:
            "Batas permintaan per menit dari penyedia AI atau kunci Anda telah tercapai.",
          suggestion:
            "Tunggu sebentar (beberapa detik) lalu coba lagi, atau tambahkan AI cadangan di menu Atur Pintar.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "ROUTING_FAILED":
        return {
          title: "Tidak Ada AI yang Cocok",
          message:
            "NEUROUTE tidak menemukan penyedia AI yang aktif dan mendukung fitur pesan Anda.",
          suggestion:
            "Pastikan layanan AI aktif di 'Pasang AI' (jika memakai Streaming, pastikan mode streaming didukung model).",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      case "INVALID_REQUEST":
        return {
          title: "Isian Belum Sesuai",
          message: err.message,
          suggestion: "Periksa kembali data yang Anda masukkan lalu coba simpan lagi.",
          technicalCode: err.code,
          requestId: err.requestId,
        };
      default:
        return {
          title: "Terjadi Kendala",
          message: err.message || "Permintaan belum bisa diproses saat ini.",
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
