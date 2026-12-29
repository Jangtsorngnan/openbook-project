@echo off
setlocal
chcp 65001 >nul
title 开放书库
echo 正在连接开放书库…
set "SITE_MODE="
if exist "%~dp0app\data\site-only" (
  set "SITE_MODE=--site-only"
  set "OBL_ENABLE_REVIEW=1"
  set "OBL_ENABLE_AI=1"
  if exist "%~dp0app\data\management.json" set /p "OBL_REVIEW_RECIPIENTS="<"%~dp0app\data\management.json"
)
call "%~dp0app\run.cmd" serve --open %SITE_MODE%
if errorlevel 1 (
  echo 请保留上方提示，按任意键关闭窗口。
  pause >nul
  exit /b 1
)
exit /b 0
