import { useEffect, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle,
  CheckCircle2,
  FolderOpen,
  Monitor,
  Save,
} from "lucide-react";
import {
  openDesktopDataFolder,
  updateDesktopPreferences,
  type DesktopInfo,
} from "@/lib/desktop-api";
import { toFriendlyError } from "@/lib/friendly-errors";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";

interface DesktopSettingsDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  desktopInfo: DesktopInfo;
}

export function DesktopSettingsDialog({
  open,
  onOpenChange,
  desktopInfo,
}: DesktopSettingsDialogProps) {
  const queryClient = useQueryClient();

  const [minimizeToTray, setMinimizeToTray] = useState(
    desktopInfo.minimize_to_tray,
  );
  const [autostart, setAutostart] = useState(desktopInfo.autostart);
  const [passwordLock, setPasswordLock] = useState(
    desktopInfo.password_lock_enabled,
  );
  const [dbMode, setDbMode] = useState<"embedded" | "external">(
    desktopInfo.db_mode,
  );
  const [externalUrl, setExternalUrl] = useState("");
  const [feedback, setFeedback] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  useEffect(() => {
    setMinimizeToTray(desktopInfo.minimize_to_tray);
    setAutostart(desktopInfo.autostart);
    setPasswordLock(desktopInfo.password_lock_enabled);
    setDbMode(desktopInfo.db_mode);
  }, [desktopInfo]);

  const saveMutation = useMutation({
    mutationFn: () =>
      updateDesktopPreferences({
        minimize_to_tray: minimizeToTray,
        autostart,
        password_lock_enabled: passwordLock,
        db_mode: dbMode,
        external_database_url:
          dbMode === "external" && externalUrl.trim()
            ? externalUrl.trim()
            : undefined,
      }),
    onSuccess: async () => {
      setErrorMsg(null);
      setFeedback(
        dbMode !== desktopInfo.db_mode
          ? "Preferensi tersimpan! Restart aplikasi NEUROUTE Desktop untuk berpindah mesin database."
          : "Preferensi Desktop berhasil disimpan dan langsung aktif.",
      );
      await queryClient.invalidateQueries({ queryKey: ["desktop", "info"] });
    },
    onError: (err) => {
      setFeedback(null);
      setErrorMsg(toFriendlyError(err).message);
    },
  });

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-lg">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <Monitor className="h-4 w-4 text-primary" />
            Preferensi NEUROUTE Desktop
          </DialogTitle>
          <DialogDescription>
            Atur perilaku aplikasi desktop, System Tray, autostart Windows, dan
            mesin database lokal.
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-4">
          {feedback && (
            <Alert variant="success">
              <CheckCircle2 className="h-4 w-4" />
              <AlertDescription className="text-xs">{feedback}</AlertDescription>
            </Alert>
          )}
          {errorMsg && (
            <Alert variant="destructive">
              <AlertCircle className="h-4 w-4" />
              <AlertDescription className="text-xs">{errorMsg}</AlertDescription>
            </Alert>
          )}

          <div className="space-y-3 rounded-lg border border-border/70 p-3.5">
            <div className="flex items-center justify-between gap-3">
              <div>
                <Label className="text-xs font-semibold">
                  Tetap Aktif di System Tray Saat Ditutup
                </Label>
                <p className="text-[11px] text-muted-foreground">
                  Gateway tetap jalan di background untuk Cursor/VS Code saat
                  jendela ditutup.
                </p>
              </div>
              <Switch
                checked={minimizeToTray}
                onCheckedChange={setMinimizeToTray}
              />
            </div>

            <div className="flex items-center justify-between gap-3">
              <div>
                <Label className="text-xs font-semibold">
                  Jalankan Otomatis Saat Windows Menyala
                </Label>
                <p className="text-[11px] text-muted-foreground">
                  NEUROUTE langsung siap dipakai begitu komputer dinyalakan.
                </p>
              </div>
              <Switch checked={autostart} onCheckedChange={setAutostart} />
            </div>

            <div className="flex items-center justify-between gap-3">
              <div>
                <Label className="text-xs font-semibold">
                  Wajibkan Login Password (Nonaktifkan Mode Pribadi 1-Klik)
                </Label>
                <p className="text-[11px] text-muted-foreground">
                  Aktifkan jika komputer ini dipakai bersama orang lain.
                </p>
              </div>
              <Switch
                checked={passwordLock}
                onCheckedChange={setPasswordLock}
              />
            </div>
          </div>

          <div className="space-y-2.5 rounded-lg border border-border/70 p-3.5">
            <div className="flex items-center justify-between">
              <Label className="text-xs font-semibold">Mesin Database</Label>
              <Badge variant="outline" className="text-[10px]">
                {desktopInfo.db_mode === "embedded"
                  ? "PostgreSQL Lokal Bawaan"
                  : "PostgreSQL Eksternal"}
              </Badge>
            </div>
            <div className="grid grid-cols-2 gap-2">
              <Button
                type="button"
                size="sm"
                variant={dbMode === "embedded" ? "default" : "outline"}
                onClick={() => setDbMode("embedded")}
              >
                Lokal Mandiri (Otomatis)
              </Button>
              <Button
                type="button"
                size="sm"
                variant={dbMode === "external" ? "default" : "outline"}
                onClick={() => setDbMode("external")}
              >
                Server / Docker Eksternal
              </Button>
            </div>
            {dbMode === "external" && (
              <div className="space-y-1 pt-1">
                <Label htmlFor="ext-db-url" className="text-xs">
                  DATABASE_URL PostgreSQL Eksternal
                </Label>
                <Input
                  id="ext-db-url"
                  type="password"
                  value={externalUrl}
                  onChange={(e) => setExternalUrl(e.target.value)}
                  placeholder={
                    desktopInfo.external_database_configured
                      ? "Sudah tersimpan (kosongkan untuk mempertahankan)"
                      : "postgres://user:pass@127.0.0.1:5432/neuroute"
                  }
                />
              </div>
            )}
          </div>

          <div className="flex items-center justify-between rounded-lg border border-border/70 bg-muted/20 px-3 py-2 text-xs">
            <div className="min-w-0">
              <div className="text-[10px] uppercase text-muted-foreground">
                Folder Data Lokal
              </div>
              <div className="truncate font-mono text-[11px]">
                {desktopInfo.data_dir}
              </div>
            </div>
            <Button
              type="button"
              size="sm"
              variant="outline"
              className="ml-2 h-7 shrink-0 text-xs"
              onClick={() => void openDesktopDataFolder()}
            >
              <FolderOpen className="h-3.5 w-3.5" />
              Buka Folder
            </Button>
          </div>
        </div>

        <DialogFooter>
          <Button
            type="button"
            variant="outline"
            onClick={() => onOpenChange(false)}
          >
            Tutup
          </Button>
          <Button
            type="button"
            onClick={() => saveMutation.mutate()}
            disabled={saveMutation.isPending}
          >
            <Save className="h-4 w-4" />
            {saveMutation.isPending ? "Menyimpan..." : "Simpan Preferensi"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
