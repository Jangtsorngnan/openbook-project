@echo off
setlocal
cd /d "%~dp0.."
git push origin main
if errorlevel 1 pause
