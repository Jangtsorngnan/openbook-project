@echo off
setlocal
cd /d "%~dp0"
chcp 65001 >nul
set PYTHONUTF8=1
set "PY=python"
if exist ".venv\Scripts\python.exe" set "PY=.venv\Scripts\python.exe"
"%PY%" -B -c "import fastapi,uvicorn,pydantic" >nul 2>&1
if errorlevel 1 (
  python -m venv .venv || exit /b 1
  ".venv\Scripts\python.exe" -m pip install -r requirements.txt || exit /b 1
  set "PY=.venv\Scripts\python.exe"
)
"%PY%" -B library.py %*
exit /b %errorlevel%
