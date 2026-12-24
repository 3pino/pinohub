; Minimal running executable used by test-preinstall.ps1 to lock pinohub.exe.
Unicode true
Name "cli-preinstall sleeper"
OutFile "cli-preinstall-sleeper.exe"
RequestExecutionLevel user
SilentInstall silent

Function .onInit
  Sleep 60000
  Quit
FunctionEnd

Section
SectionEnd
