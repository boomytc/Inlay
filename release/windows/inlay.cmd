@rem Starts inlay from cmd or PowerShell. --launcher lets inlay.exe start its window in the background,
@rem so the command returns instead of waiting for inlay to exit.
@"%~dp0..\inlay.exe" --launcher %*
