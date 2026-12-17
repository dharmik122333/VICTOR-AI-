@echo off
setlocal
cd /d "%~dp0"
set "FREEFALL_CONFIRMATIONS=false"
start "Victor Brain" "%~dp0.venv\Scripts\python.exe" -m freefall serve --provider gemini:gemini-2.5-flash --stt off
timeout /t 2 /nobreak >nul
start "" "C:\Users\dharm\.gemini\antigravity\scratch\ft\release\freefall-windows.exe" --gui
