@echo off
setlocal
title NEUROUTE — Intelligent AI Model Router & Gateway
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\start-neuroute.ps1" %*
if errorlevel 1 (
    echo.
    echo NEUROUTE launcher exited with an error. Press any key to close...
    pause >nul
)
endlocal
