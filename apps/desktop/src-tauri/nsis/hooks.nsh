!ifdef MUI_ICON
  !ifdef MUI_UNICON
    !undef MUI_UNICON
  !endif
  !define MUI_UNICON "${MUI_ICON}"
!endif

!macro NSIS_HOOK_PREINSTALL
  ; Gracefully stop any running Synvero & background daemon instances before upgrading.
  ; Avoid /T so an in-app silent upgrade never terminates its own installer process tree.
  nsExec::ExecToLog 'taskkill /IM synvero.exe'
  nsExec::ExecToLog 'taskkill /IM synvero-daemon.exe'
  Sleep 600
  nsExec::ExecToLog 'taskkill /F /IM synvero.exe'
  nsExec::ExecToLog 'taskkill /F /IM synvero-daemon.exe'
  Sleep 300
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Ask Windows shell to refresh shortcut icons after upgrade (without restarting Explorer).
  System::Call 'shell32.dll::SHChangeNotify(l, l, i, i) v (0x08000000, 0, 0, 0)'
  ; On silent in-app upgrades (/S), relaunch Synvero visibly via ShellExecute (SW_SHOWNORMAL).
  IfSilent 0 skip_silent_relaunch
    ExecShell "open" "$INSTDIR\synvero.exe"
  skip_silent_relaunch:
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Stop running Synvero & background daemon instances before removing binaries.
  nsExec::ExecToLog 'taskkill /IM synvero.exe'
  nsExec::ExecToLog 'taskkill /IM synvero-daemon.exe'
  Sleep 600
  nsExec::ExecToLog 'taskkill /F /IM synvero.exe'
  nsExec::ExecToLog 'taskkill /F /IM synvero-daemon.exe'
  Sleep 300
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; Let the user choose whether to keep or remove Synvero settings, database, and logs.
  ; Skipped during silent upgrades (/S).
  IfSilent skip_data_prompt
  StrCmp $LANGUAGE 1031 prompt_de prompt_en

  prompt_de:
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 \
      "Möchtest du auch alle Synvero-Anwendungsdaten (Einstellungen, Aufträge, Datenbank & Logs) löschen?" \
      IDNO skip_data_prompt
    Goto do_delete_data

  prompt_en:
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 \
      "Do you also want to delete Synvero application data (settings, sync jobs, database, and logs)?" \
      IDNO skip_data_prompt

  do_delete_data:
    RMDir /r "$APPDATA\Synvero"
    RMDir /r "$LOCALAPPDATA\Synvero"
    RMDir /r "$APPDATA\io.synvero.Synvero"
    RMDir /r "$LOCALAPPDATA\io.synvero.Synvero"
  skip_data_prompt:
!macroend
