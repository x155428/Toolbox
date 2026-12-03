@echo off
REM ================================================================
REM  Toolbox ? one-click release build
REM
REM  Output:   %ROOT%\Toolbox\   (deploy-ready tree)
REM  Sources:  cargo build (3 crates) + resource\ (runtime deps)
REM ================================================================
setlocal enabledelayedexpansion

REM ------- flags -------
set "BUILD_ONLY=0"
set "SKIP_WEB=0"
set "SKIP_RUST=0"
set "OUTPUT_DIR="

:parse_args
if "%~1"=="" goto :parse_done
if /i "%~1"=="--build-only"   set "BUILD_ONLY=1"
if /i "%~1"=="-build-only"   set "BUILD_ONLY=1"
if /i "%~1"=="--skip-web"    set "SKIP_WEB=1"
if /i "%~1"=="-skip-web"    set "SKIP_WEB=1"
if /i "%~1"=="--skip-rust"   set "SKIP_RUST=1"
if /i "%~1"=="-skip-rust"   set "SKIP_RUST=1"
if /i "%~1"=="-o"            set "OUTPUT_DIR=%~2"& shift
if /i "%~1"=="--output"      set "OUTPUT_DIR=%~2"& shift
shift
goto :parse_args
:parse_done

set "ROOT=%~dp0"
set "RES=%ROOT%resource"
if "%OUTPUT_DIR%"=="" set "OUTPUT_DIR=%ROOT%Toolbox"

echo.
echo ============================================================
echo  Toolbox Build
echo   Source : %ROOT%
echo   Assets : %RES%
echo   Output : %OUTPUT_DIR%
echo ============================================================

REM ------- check resource -------
if not exist "%RES%" (
    echo.
    echo ERROR: resource\ directory not found at %RES%
    echo Build aborted.
    exit /b 1
)

REM ================================================================
REM  1.  Rust release build
REM ================================================================
if "%SKIP_RUST%"=="1" (
    echo [rust] skipped.
    goto :step2_web
)

echo.
echo ============================================================
echo [rust] cargo build --release
echo ============================================================

pushd "%ROOT%"
call cargo build --release
if errorlevel 1 ( echo ERROR: toolbox build failed. & popd & goto :fatal )
popd

pushd "%ROOT%service"
call cargo build --release
if errorlevel 1 ( echo ERROR: toolbox_service build failed. & popd & goto :fatal )
popd

pushd "%ROOT%passwordManageServerRust"
call cargo build --release
if errorlevel 1 ( echo ERROR: passwordManageServer build failed. & popd & goto :fatal )
popd

REM ================================================================
REM  2.  Vue frontend build
REM ================================================================
:step2_web
if "%SKIP_WEB%"=="1" (
    echo [web] skipped.
    goto :step3_copy
)

echo.
echo ============================================================
echo [web] passwordManageWeb build
echo ============================================================

pushd "%ROOT%passwordManageWeb"
if not exist "node_modules" (
    echo   ^> npm install
    call npm.cmd install --no-audit --no-fund
    if errorlevel 1 ( echo ERROR: npm install failed. & popd & goto :fatal )
)
echo   ^> npm run build
call npm.cmd run build
if errorlevel 1 ( echo ERROR: npm run build failed. & popd & goto :fatal )
popd

REM ================================================================
REM  3.  Stage Toolbox/ output tree
REM ================================================================
:step3_copy
if "%BUILD_ONLY%"=="1" (
    echo. && echo BUILD_ONLY mode, done. && exit /b 0
)

echo.
echo ============================================================
echo [copy] staging to %OUTPUT_DIR%
echo ============================================================

REM 服务若从 %OUTPUT_DIR%\service 运行，exe 被占用会让下面的 rmdir/copy 失败，
REM 所以先停服务，staging 完成后再把新 exe 覆盖到服务路径并启动。
set "SVC_NAME=ToolboxService"
set "SVC_BIN="
set "SVC_STOPPED=0"
sc.exe query "%SVC_NAME%" >nul 2>&1
if errorlevel 1 goto :stage_begin
for /f "tokens=2,*" %%A in ('sc.exe qc "%SVC_NAME%" ^| findstr /i "BINARY_PATH_NAME"') do set "SVC_BIN=%%B"
set "SVC_BIN=%SVC_BIN:"=%"
if "%SVC_BIN%"=="" goto :stage_begin

sc.exe stop "%SVC_NAME%" >nul 2>&1
set /a waited=0
:stage_wait_stop
sc.exe query "%SVC_NAME%" | find "STOPPED" >nul 2>&1
if not errorlevel 1 goto :stage_stopped
if %waited% geq 15 goto :stage_kill
ping -n 2 127.0.0.1 >nul
set /a waited+=1
goto :stage_wait_stop
:stage_kill
echo   ! service did not stop in 15s, killing process
taskkill /f /im toolbox_service.exe >nul 2>&1
ping -n 2 127.0.0.1 >nul
:stage_stopped
set "SVC_STOPPED=1"
echo   ^> service stopped for staging

:stage_begin
if exist "%OUTPUT_DIR%" rmdir /s /q "%OUTPUT_DIR%"
mkdir "%OUTPUT_DIR%" 2>nul

REM --- 3a. toolbox.exe at root ---
if exist "%ROOT%target\release\toolbox.exe" (
    copy /y "%ROOT%target\release\toolbox.exe" "%OUTPUT_DIR%\" >nul
    echo   + toolbox.exe
) else (
    echo   ! missing target\release\toolbox.exe
)

REM --- 3e. service\ (install.bat / uninstall.bat / toolbox_service.exe) ---
mkdir "%OUTPUT_DIR%\service" 2>nul
for %%F in (install.bat uninstall.bat) do (
    if exist "%ROOT%service\%%F" copy /y "%ROOT%service\%%F" "%OUTPUT_DIR%\service\" >nul
)
REM exe 放在 service\ 子目录，install.bat 用 %~dp0toolbox_service.exe 定位
if exist "%ROOT%service\target\release\toolbox_service.exe" (
    copy /y "%ROOT%service\target\release\toolbox_service.exe" "%OUTPUT_DIR%\service\" >nul
)
echo   + service\

REM --- 3b. lib\sqlite3.dll + Everything64.dll (from resource\) ---
mkdir "%OUTPUT_DIR%\lib" 2>nul
for %%F in (sqlite3.dll Everything64.dll) do (
    if exist "%RES%\%%F" (
        copy /y "%RES%\%%F" "%OUTPUT_DIR%\lib\" >nul
        echo   + lib\%%F
    )
)

REM --- 3c. db\ placeholder (workspace.db auto-creates) ---
mkdir "%OUTPUT_DIR%\db" 2>nul

REM --- 3d. passwordManageServer\ (exe + conf + crt + db) ---
mkdir "%OUTPUT_DIR%\passwordManageServer\conf"   2>nul
mkdir "%OUTPUT_DIR%\passwordManageServer\crt"    2>nul
mkdir "%OUTPUT_DIR%\passwordManageServer\db"     2>nul

REM exe
if exist "%ROOT%passwordManageServerRust\target\release\passwordManageServer.exe" (
    copy /y "%ROOT%passwordManageServerRust\target\release\passwordManageServer.exe" "%OUTPUT_DIR%\passwordManageServer\" >nul
)

REM config: resource\sysConf.toml ????? conf\sysConf.example.toml ????
if exist "%RES%\sysConf.toml" (
    copy /y "%RES%\sysConf.toml" "%OUTPUT_DIR%\passwordManageServer\conf\" >nul
) else if exist "%ROOT%passwordManageServerRust\conf\sysConf.example.toml" (
    copy /y "%ROOT%passwordManageServerRust\conf\sysConf.example.toml" "%OUTPUT_DIR%\passwordManageServer\conf\" >nul
)

REM certs: resource\crt\ ?????
for %%F in ("%RES%\crt\*") do (
    if exist %%F copy /y %%F "%OUTPUT_DIR%\passwordManageServer\crt\" >nul
)

REM init scripts (?? db\ ?????????)
for %%F in (initDb.sql initUserConfTable.sql) do (
    if exist "%RES%\%%F" copy /y "%RES%\%%F" "%OUTPUT_DIR%\passwordManageServer\db\" >nul
)

echo   + passwordManageServer\


REM --- 3f. web\ (passwordManageWeb\dist) ---
if exist "%ROOT%passwordManageWeb\dist" (
    xcopy "%ROOT%passwordManageWeb\dist" "%OUTPUT_DIR%\web\" /e /q /y >nul
    echo   + web\
) else (
    echo   ! passwordManageWeb\dist not found
)

REM ================================================================
REM  3h. 恢复服务：新 exe 覆盖到服务注册路径后重新启动
REM ================================================================
if "%SVC_STOPPED%"=="0" goto :deploy_service_done

if "%SKIP_RUST%"=="1" goto :deploy_service_start
if not exist "%ROOT%service\target\release\toolbox_service.exe" goto :deploy_service_start
if "%SVC_BIN%"=="" goto :deploy_service_start
REM 常规情况服务路径就是 staging 输出，3e 已拷好，无需重复复制
if /i "%SVC_BIN%"=="%OUTPUT_DIR%\service\toolbox_service.exe" goto :deploy_service_start

copy /y "%ROOT%service\target\release\toolbox_service.exe" "%SVC_BIN%" >nul
if errorlevel 1 (
    echo   ! failed to overwrite %SVC_BIN%
) else (
    echo   + replaced %SVC_BIN%
)

:deploy_service_start
sc.exe start "%SVC_NAME%" >nul 2>&1
sc.exe query "%SVC_NAME%" | find "RUNNING" >nul 2>&1
if errorlevel 1 (
    echo   ! service restart failed - run service\install.bat as admin
) else (
    echo   + service restarted
)

:deploy_service_done

REM --- 3g. README.txt ---
(
echo Toolbox
echo =======
echo.
echo Main programs at root:
echo   toolbox.exe                 Desktop app ^(GPUI^)
echo   toolbox_service.exe         Optional Windows service
echo.
echo lib\  Runtime DLLs
echo   sqlite3.dll                 Required
echo   Everything64.dll            Optional ^(void^)
echo.
echo db\    Workspace DB auto-creates on first run
echo.
echo passwordManageServer\         Password manager backend ^(HTTPS^)
echo   passwordManageServer.exe
echo   conf\sysConf.toml          Edit host/domain before deploy
echo   crt\                       Self-signed test certs
echo   db\passwdManage.db         Auto-creates
echo.
echo service\  install.bat / uninstall.bat
echo web\      password manager frontend ^(vite build^)
) > "%OUTPUT_DIR%\README.txt"

REM ================================================================
REM  4.  Summary
REM ================================================================
echo.
echo ============================================================
echo  Done.
echo ============================================================
echo   Output : %OUTPUT_DIR%
echo.
echo   Top-level:
dir /b "%OUTPUT_DIR%" 2>nul
echo.
exit /b 0

:fatal
echo.
echo ============================================================
echo  BUILD FAILED -- see errors above.
echo ============================================================
exit /b 1
