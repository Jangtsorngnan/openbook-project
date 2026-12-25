@echo off
setlocal
cd /d "%~dp0"
chcp 65001 >nul
rem Use the physical project root when launched through a directory junction.
for /f "usebackq delims=" %%D in (`powershell.exe -NoProfile -NonInteractive -Command "[Console]::OutputEncoding=[Text.UTF8Encoding]::new(); $project=Get-Item -LiteralPath (Split-Path -Parent $PWD.Path); if ($project.LinkType -eq 'Junction') { Join-Path $project.Target[0] 'app' }"`) do cd /d "%%D"
rem Source checkouts rebuild before launch; binary packages carry no Cargo.toml.
if not exist "%~dp0Cargo.toml" goto packaged
where cargo.exe >nul 2>&1
if errorlevel 1 goto prebuilt
 echo 正在检查 Rust 发布版构建…
cargo build --manifest-path "%~dp0Cargo.toml" --target-dir "%~dp0target" --locked --release --no-default-features
if errorlevel 1 exit /b 1
set "EXE=%~dp0target\release\openbook-server.exe"
if not exist "%EXE%" goto toolchain_missing
goto run
:prebuilt
set "EXPECTED="
for /f "tokens=3" %%V in ('findstr /b /c:"version = " "%~dp0Cargo.toml"') do if not defined EXPECTED set "EXPECTED=%%~V"
if not defined EXPECTED goto toolchain_missing
set "EXE=%~dp0openbook-server.exe"
if exist "%EXE%" goto verify_version
set "EXE=%~dp0target\release\openbook-server.exe"
if not exist "%EXE%" goto toolchain_missing
:verify_version
set "ACTUAL="
for /f "delims=" %%L in ('""%EXE%" --version"') do for %%V in (%%L) do set "ACTUAL=%%V"
if not "%ACTUAL%"=="%EXPECTED%" (
  echo 已有程序不是本次源码的版本，请下载匹配版本或安装 Rust 重新编译。
  exit /b 1
)
goto run
:packaged
set "EXE=%~dp0openbook-server.exe"
if exist "%EXE%" goto run
:toolchain_missing
echo 未找到 OpenBook 发布版或 Cargo 工具链。
echo 请将对应 Windows 发布版 openbook-server.exe 放在本目录，
echo 或安装 Rust stable 后重新启动：https://rustup.rs/
exit /b 1
:run
"%EXE%" %*
exit /b %errorlevel%
