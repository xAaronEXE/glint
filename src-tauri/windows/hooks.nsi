; Glint NSIS installer hooks.
;
; Updates replace the old version in place. Before Tauri copies the new files,
; remove the old executable and bundled FFmpeg so no files from the previous
; version stay behind. Settings, the clip library, clips, logs and the replay
; cache live outside these paths (or in sibling folders) and are kept.

!macro NSIS_HOOK_PREINSTALL
  Delete "$INSTDIR\glint.exe"
  RMDir /r "$INSTDIR\bin"
!macroend
