@echo off
rem Build Smart Torque Meter: one exe, no runtime to install.
setlocal
cd /d "%~dp0"
set "PATH=%USERPROFILE%\.cargo\bin;%LOCALAPPDATA%\mingw-binutils\bin;%PATH%"

cargo build --release || goto :fail
if not exist dist mkdir dist
copy /y target\release\SmartTorqueMeter.exe dist\SmartTorqueMeter.exe >nul || goto :fail
echo.
echo Built dist\SmartTorqueMeter.exe
exit /b 0

:fail
echo Build failed.
exit /b 1
