; NSIS installer hooks (tauri.conf.json > bundle > windows > nsis > installerHooks).
; Registers avenue:// links (the website's "Install with launcher") to open the launcher with the link as its one
; argument (src/deep_link.rs), and removes the registration on uninstall. SHCTX is the per-user or per-machine
; hive, whichever the installer runs in.

!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr SHCTX "Software\Classes\avenue" "" "URL:Avenue"
  WriteRegStr SHCTX "Software\Classes\avenue" "URL Protocol" ""
  WriteRegStr SHCTX "Software\Classes\avenue\DefaultIcon" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\",0"
  WriteRegStr SHCTX "Software\Classes\avenue\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  DeleteRegKey SHCTX "Software\Classes\avenue"
!macroend
