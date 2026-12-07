@echo off
cd /d "%~dp0"
echo Building DualNet.exe with PyInstaller...
python -m PyInstaller --noconfirm --onefile --noconsole --name DualNet --add-data "static;static" app.py
if %ERRORLEVEL% neq 0 (
  echo Build failed. Make sure PyInstaller is installed: pip install pyinstaller
  pause
  exit /b 1
)
echo.
echo Build complete: dist\DualNet.exe
pause
