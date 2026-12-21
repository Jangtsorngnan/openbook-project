@echo off
chcp 65001 >nul
cd /d "%~dp0"
if not exist "target\release\openbook-server.exe" (
  echo 未找到 target\release\openbook-server.exe，请先执行 cargo build --release
  pause
  exit /b 1
)
"target\release\openbook-server.exe" serve --open %*
