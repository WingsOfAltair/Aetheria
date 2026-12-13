@echo off
rem ===========================================================================
rem  Aetheria build script
rem    [1/2] Web client  -> web\dist\  full web bundle (html/js/web.config + wasm)
rem    [2/2] Native exes -> dist\aetheria.exe        desktop client
rem                         dist\aetheria-server.exe  server, serves web\dist
rem                         dist\leveltool.exe        level editor
rem  Run from anywhere. Outputs land next to this script.
rem  Note: start the server / level editor from the project root so they find
rem        aetheria.sqlite, aetheria_levels.sqlite and web\dist.
rem ===========================================================================
setlocal
cd /d "%~dp0"

where cargo >nul 2>nul
if errorlevel 1 (
    echo [error] cargo not found on PATH.
    echo         Install rustup, or add %USERPROFILE%\.cargo\bin to PATH.
    exit /b 1
)

echo.
echo == [1/2] Web client (WASM) ==============================================
cargo build --release --target wasm32-unknown-unknown -p aetheria-web
if errorlevel 1 (
    echo.
    echo [FAIL] web build failed.
    exit /b 1
)
if not exist "web\dist" mkdir "web\dist"
copy /Y "web\src\index.html" "web\dist\index.html" >nul
copy /Y "web\src\aetheria.js" "web\dist\aetheria.js" >nul
copy /Y "web\src\web.config" "web\dist\web.config" >nul
copy /Y "target\wasm32-unknown-unknown\release\aetheria_web.wasm" "web\dist\aetheria_bg.wasm" >nul
copy /Y "target\wasm32-unknown-unknown\release\aetheria_web.wasm" "web\dist\aetheria.wasm" >nul
echo        web\dist\index.html + aetheria.js + web.config   static web bundle
echo        web\dist\aetheria_bg.wasm   web client, served by the server

echo.
echo == [2/2] Desktop client + server + level editor =========================
cargo build --release -p aetheria-desktop -p aetheria-server -p leveltool
if errorlevel 1 (
    echo.
    echo [FAIL] native build failed.
    exit /b 1
)
if not exist "dist" mkdir "dist"
copy /Y "target\release\aetheria-desktop.exe" "dist\aetheria.exe" >nul
copy /Y "target\release\aetheria-server.exe" "dist\aetheria-server.exe" >nul
copy /Y "target\release\leveltool.exe" "dist\leveltool.exe" >nul

echo.
echo == Build complete =========================================================
echo   Web client : web\dist\index.html + aetheria_bg.wasm
echo   Desktop    : dist\aetheria.exe
echo   Server     : dist\aetheria-server.exe    http://localhost:1337
echo   Level edit : dist\leveltool.exe
echo.
echo   Tip: start the server from the project root so it finds
echo        aetheria.sqlite, aetheria_levels.sqlite and web\dist.
echo ===========================================================================
endlocal