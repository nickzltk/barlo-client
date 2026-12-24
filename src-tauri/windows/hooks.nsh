; Tauri NSIS hooks for Barlo Client.
!macro NSIS_HOOK_PREUNINSTALL
  ; Never remove user data/mod during an updater/update uninstall pass.
  StrCmp $UpdateMode 1 barlo_cleanup_done
  DetailPrint "Removing Barlo Client data and Client Bridge Mod..."
  IfFileExists "$INSTDIR\barlo-client.exe" 0 barlo_cleanup_fallback
  ExecWait '"$INSTDIR\barlo-client.exe" --uninstall-cleanup' $0
  IntCmp $0 0 barlo_cleanup_done
  barlo_cleanup_fallback:
    RMDir /r "$APPDATA\com.nickzltk.barlo-client"
  barlo_cleanup_done:
!macroend
