; Versions 1 and 2 of the app were built with Electron and were installed into
; a different folder. Remove that old copy silently before installing, so that
; only one Project Launcher is left. The user's data is not touched.

!macro PL_REMOVE_ELECTRON_VERSION DIR NAME
  ${If} ${FileExists} "$LOCALAPPDATA\Programs\${DIR}\Uninstall ${NAME}.exe"
    Push $0
    nsExec::Exec 'taskkill /F /IM "${NAME}.exe"'
    Pop $0
    ; _?= makes the old uninstaller run in place, so ExecWait really waits for it
    ExecWait '"$LOCALAPPDATA\Programs\${DIR}\Uninstall ${NAME}.exe" /S _?=$LOCALAPPDATA\Programs\${DIR}'
    Delete "$LOCALAPPDATA\Programs\${DIR}\Uninstall ${NAME}.exe"
    RMDir "$LOCALAPPDATA\Programs\${DIR}"
    Pop $0
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro PL_REMOVE_ELECTRON_VERSION "project-launcher" "Project Launcher"
  !insertmacro PL_REMOVE_ELECTRON_VERSION "my-desktop-order" "My Desktop Order"
!macroend
