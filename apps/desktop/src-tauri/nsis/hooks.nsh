!macro NSIS_HOOK_PREINSTALL
  ; Gracefully stop any running Synvero & background daemon instances before upgrading.
  nsExec::ExecToLog 'taskkill /IM synvero.exe /T'
  nsExec::ExecToLog 'taskkill /IM synvero-daemon.exe /T'
  Sleep 600
  nsExec::ExecToLog 'taskkill /F /IM synvero.exe /T'
  nsExec::ExecToLog 'taskkill /F /IM synvero-daemon.exe /T'
  Sleep 300
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Ask Windows shell to refresh shortcut icons after upgrade (without restarting Explorer).
  System::Call 'shell32.dll::SHChangeNotify(l, l, i, i) v (0x08000000, 0, 0, 0)'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Stop running Synvero & background daemon instances before removing binaries.
  nsExec::ExecToLog 'taskkill /IM synvero.exe /T'
  nsExec::ExecToLog 'taskkill /IM synvero-daemon.exe /T'
  Sleep 600
  nsExec::ExecToLog 'taskkill /F /IM synvero.exe /T'
  nsExec::ExecToLog 'taskkill /F /IM synvero-daemon.exe /T'
  Sleep 300
!macroend

LangString UNINSTALL_DELETE_DATA ${LANG_ENGLISH} "Do you also want to delete Synvero application data (settings, sync jobs, database, and logs)?"
LangString UNINSTALL_DELETE_DATA ${LANG_GERMAN} "Möchtest du auch alle Synvero-Anwendungsdaten (Einstellungen, Aufträge, Datenbank & Logs) löschen?"

!macro NSIS_HOOK_POSTUNINSTALL
  ; Let the user choose whether to keep or remove Synvero settings, database, and logs.
  ; Skipped during silent upgrades (/S).
  IfSilent skip_data_prompt
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 \
    "$(UNINSTALL_DELETE_DATA)" \
    IDNO skip_data_prompt
    RMDir /r "$APPDATA\Synvero"
    RMDir /r "$LOCALAPPDATA\Synvero"
    RMDir /r "$APPDATA\io.synvero.Synvero"
    RMDir /r "$LOCALAPPDATA\io.synvero.Synvero"
  skip_data_prompt:
!macroend
