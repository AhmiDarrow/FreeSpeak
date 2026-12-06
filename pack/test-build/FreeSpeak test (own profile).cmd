@echo off
rem Runs this test build with its own profile in the test-profile folder beside it.
start "" "%~dp0FreeSpeak.exe" --data "%~dp0test-profile"
