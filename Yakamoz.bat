@echo off
rem Yakamoz AI'yi cift tiklamayla baslatir (baslat.ps1'i calistirir).
rem Servis hazir olunca tarayici kendiliginden acilir. Kapatmak icin bu pencerede Ctrl+C.
title Yakamoz AI
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0baslat.ps1"
if errorlevel 1 pause
