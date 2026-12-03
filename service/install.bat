@echo off
setlocal EnableExtensions
rem Keep install.bat and toolbox_service.exe in the same directory.
rem The exe path is resolved relative to this script, no target/cargo needed.
cd /d "%~dp0"

net session >nul 2>&1
if errorlevel 1 (
    echo Please run this script as Administrator.
    exit /b 1
)

set "SVC_NAME=ToolboxService"
set "LEGACY_NAME=ToolboxNetService"
set "SVC_EXE=%~dp0toolbox_service.exe"

if not exist "%SVC_EXE%" (
    echo Service executable not found: %SVC_EXE%
    echo Keep install.bat and toolbox_service.exe in the same folder.
    exit /b 1
)

rem Older versions registered the helper as ToolboxNetService; remove it so
rem that only one instance of the service stays installed.
sc.exe query "%LEGACY_NAME%" >nul 2>&1
if not errorlevel 1 (
    echo Removing legacy service %LEGACY_NAME% ...
    sc.exe stop "%LEGACY_NAME%" >nul 2>&1
    timeout /t 2 /nobreak >nul
    taskkill /F /IM toolbox_net_service.exe >nul 2>&1
    sc.exe delete "%LEGACY_NAME%" >nul 2>&1
    timeout /t 2 /nobreak >nul
)

sc.exe query "%SVC_NAME%" >nul 2>&1
if errorlevel 1 goto not_installed

echo Stopping existing service ...
sc.exe stop "%SVC_NAME%" >nul 2>&1
rem Wait until the service is really stopped (max 15s). Replacing the exe
rem while the old process is alive would fail.
set /a waited=0
:wait_stop
sc.exe query "%SVC_NAME%" | find "STOPPED" >nul 2>&1
if not errorlevel 1 goto stopped
if %waited% geq 15 goto force_kill
timeout /t 1 /nobreak >nul
set /a waited+=1
goto wait_stop
:force_kill
echo Service did not stop in time; killing process ...
taskkill /F /IM toolbox_service.exe >nul 2>&1
ping -n 2 127.0.0.1 >nul
:stopped
sc.exe delete "%SVC_NAME%" >nul 2>&1
rem Give SCM a moment to release handles, otherwise create may fail with 1072.
ping -n 2 127.0.0.1 >nul

:not_installed
echo Stopping any leftover toolbox_service processes ...
taskkill /F /IM toolbox_service.exe >nul 2>&1
ping -n 2 127.0.0.1 >nul

echo Installing %SVC_NAME% ...
sc.exe create "%SVC_NAME%" binPath= "\"%SVC_EXE%\"" start= auto obj= LocalSystem displayName= "Toolbox Service"
if errorlevel 1 (
    echo Service installation failed.
    exit /b 1
)

sc.exe description "%SVC_NAME%" "High-privilege helper service for Toolbox (network config, environment variables)."
sc.exe start "%SVC_NAME%"
if errorlevel 1 (
    echo Service installed but failed to start. Start it manually with: sc.exe start %SVC_NAME%
    exit /b 1
)

echo.
echo Installed and started: %SVC_NAME%
echo Named pipe: \\.\pipe\ToolboxService
exit /b 0
