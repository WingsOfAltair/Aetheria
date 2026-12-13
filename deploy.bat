@echo off
rem Aetheria IIS deploy: elevates via UAC, copies web/dist -> C:\inetpub\wwwroot\Aetheria
set "SRC=%~dp0web\dist"
set "DST=C:\inetpub\wwwroot\Aetheria"

powershell -NoProfile -Command "if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { Start-Process -FilePath '%~f0' -Verb RunAs; exit 42 }"
if errorlevel 42 exit /b 0  rem elevated instance is handling the copy

if not exist "%DST%" mkdir "%DST%"
copy /Y "%SRC%\index.html" "%DST%\" || goto :err
copy /Y "%SRC%\aetheria.js" "%DST%\" || goto :err
copy /Y "%SRC%\aetheria.wasm" "%DST%\" || goto :err
copy /Y "%SRC%\aetheria_bg.wasm" "%DST%\" || goto :err
copy /Y "%SRC%\web.config" "%DST%\" || goto :err
echo Deployed:
dir /b "%DST%"
echo OK
exit /b 0
:err
echo DEPLOY FAILED
exit /b 1
