; NEUROUTE Desktop NSIS Lifecycle Hooks (v1.2.3)
; Gracefully stops ONLY NEUROUTE's private embedded PostgreSQL inside
; `%LOCALAPPDATA%\io.neuroute.desktop\pg-runtime` before installing, upgrading,
; or uninstalling so upgrades never leave orphaned `postgres.exe` locks behind.

!macro NEUROUTE_STOP_LOCAL_POSTGRES
  IfFileExists "$LOCALAPPDATA\io.neuroute.desktop\pg-runtime\16.6.0\bin\pg_ctl.exe" 0 +3
    IfFileExists "$LOCALAPPDATA\io.neuroute.desktop\pgdata\postmaster.pid" 0 +2
      nsExec::ExecToLog `"$LOCALAPPDATA\io.neuroute.desktop\pg-runtime\16.6.0\bin\pg_ctl.exe" -D "$LOCALAPPDATA\io.neuroute.desktop\pgdata" stop -m fast`

  nsExec::ExecToLog `powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -Command "$$p = (Join-Path $$env:LOCALAPPDATA 'io.neuroute.desktop\pg-runtime\').ToLowerInvariant(); Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { $$_.Name -eq 'postgres.exe' -and $$_.ExecutablePath -and $$_.ExecutablePath.ToLowerInvariant().StartsWith($$p) } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue }"`
  Sleep 500
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro NEUROUTE_STOP_LOCAL_POSTGRES
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro NEUROUTE_STOP_LOCAL_POSTGRES
!macroend
