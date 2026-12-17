@echo off
setlocal
cd /d "%~dp0"

set "VICTOR_EXE=%~dp0bin\freefall-windows.exe"
if not exist "%VICTOR_EXE%" if exist "C:\Users\dharm\.gemini\antigravity\scratch\ft\release\freefall-windows.exe" (
    set "VICTOR_EXE=C:\Users\dharm\.gemini\antigravity\scratch\ft\release\freefall-windows.exe"
)
if not exist "%VICTOR_EXE%" if exist "%~dp0clients\target\release\freefall-windows.exe" (
    set "VICTOR_EXE=%~dp0clients\target\release\freefall-windows.exe"
)
if not exist "%VICTOR_EXE%" (
    echo Victor GUI binary not found. Run:
    echo   powershell -ExecutionPolicy Bypass -File "%~dp0scripts\setup-windows.ps1"
    pause
    exit /b 1
)

if not exist "%~dp0.venv\Scripts\python.exe" (
    echo Python virtual environment not found at .venv. Run:
    echo   powershell -ExecutionPolicy Bypass -File "%~dp0scripts\setup-windows.ps1"
    pause
    exit /b 1
)

set "FREEFALL_CONFIRMATIONS=false"
start "Victor Brain" "%~dp0.venv\Scripts\python.exe" -m freefall serve
timeout /t 2 /nobreak >nul
start "" "%VICTOR_EXE%" --gui
