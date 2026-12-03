@echo off
setlocal EnableExtensions
rem Keep uninstall.bat and toolbox_service.exe in the same directory.
cd /d "%~dp0"

net session >nul 2>&1
if errorlevel 1 (
    echo Please run this script as Administrator.
    exit /b 1
)

set "SVC_NAME=ToolboxService"
set "LEGACY_NAME=ToolboxNetService"

set "FOUND=0"
sc.exe query "%SVC_NAME%" >nul 2>&1
if not errorlevel 1 set "FOUND=1"
sc.exe query "%LEGACY_NAME%" >nul 2>&1
if not errorlevel 1 set "FOUND=1"
if "%FOUND%"=="0" (
    echo Service is not installed: %SVC_NAME%
    exit /b 0
)

rem Remove the legacy ToolboxNetService as well, then the current name.
call :remove_service "%LEGACY_NAME%" toolbox_net_service.exe
call :remove_service "%SVC_NAME%" toolbox_service.exe

echo.
echo Uninstalled: %SVC_NAME%
exit /b 0

:remove_service
sc.exe query "%~1" >nul 2>&1
if errorlevel 1 goto :eof

echo Stopping %~1 ...
sc.exe stop "%~1" >nul 2>&1
rem Wait until STOPPED before deleting, otherwise the service is only marked
rem for deletion and the exe stays locked.
set /a waited=0
:wait_stop
sc.exe query "%~1" | find "STOPPED" >nul 2>&1
if not errorlevel 1 goto stopped
if %waited% geq 15 goto force_kill
timeout /t 1 /nobreak >nul
set /a waited+=1
goto wait_stop
:force_kill
echo Service did not stop in time; killing process ...
taskkill /F /IM %~2 >nul 2>&1
ping -n 2 127.0.0.1 >nul
:stopped

echo Deleting %~1 ...
sc.exe delete "%~1"
if errorlevel 1 echo Service deletion failed. Reboot may be required.
goto :eof
