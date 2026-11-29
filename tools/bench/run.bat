@echo off
rem Double-click me. Runs the benchmark and writes bench_report_*.txt in this folder.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0run.ps1" %*
echo.
echo Finished. Send the newest bench_report_*.txt file in this folder.
pause
