@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "HARBORDOCK_COEXIST_ROOT="
set "APP=%~dp0HarborDock.exe"
if exist "%APP%" goto launch
set "APP=%~dp0bin\HarborDock.exe"
set "HARBORDOCK_COEXIST_ROOT=%~dp0TrialData"
if not exist "%APP%" exit /b 2
:launch
if /i "%~1"=="--build-info" goto info
start "" "%APP%" --try
exit /b %errorlevel%
:info
"%APP%" --try --build-info
exit /b %errorlevel%
