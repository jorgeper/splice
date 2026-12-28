; Offers Splice under Open with for image files, and takes no type over.
;
; Tauri's own "fileAssociations" write the default program of each type, which
; would open the person's images in Splice from then on. These hooks only add
; Splice beside the programs that are there. The person can still make it the
; default in Windows, which reads the Capabilities key for that.
;
; Every key is named after the bundle identifier: other programs are called
; Splice too.

!macro SPLICE_EACH_IMAGE_TYPE ACTION
  !insertmacro ${ACTION} "png" "PNG image"
  !insertmacro ${ACTION} "jpg" "JPEG image"
  !insertmacro ${ACTION} "jpeg" "JPEG image"
  !insertmacro ${ACTION} "webp" "WebP image"
  !insertmacro ${ACTION} "bmp" "BMP image"
  !insertmacro ${ACTION} "gif" "GIF image"
!macroend

!macro SPLICE_OFFER EXT DESCRIPTION
  WriteRegStr SHCTX "Software\Classes\${BUNDLEID}.${EXT}" "" "${DESCRIPTION}"
  WriteRegStr SHCTX "Software\Classes\${BUNDLEID}.${EXT}\DefaultIcon" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\",0"
  WriteRegStr SHCTX "Software\Classes\${BUNDLEID}.${EXT}\shell\open" "FriendlyAppName" "${PRODUCTNAME}"
  WriteRegStr SHCTX "Software\Classes\${BUNDLEID}.${EXT}\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
  WriteRegStr SHCTX "Software\Classes\.${EXT}\OpenWithProgids" "${BUNDLEID}.${EXT}" ""
  WriteRegStr SHCTX "Software\${BUNDLEID}\Capabilities\FileAssociations" ".${EXT}" "${BUNDLEID}.${EXT}"
!macroend

; The keys of the type itself stay, also when they are empty now: they are
; shared with every other program that opens it.
!macro SPLICE_WITHDRAW EXT DESCRIPTION
  DeleteRegValue SHCTX "Software\Classes\.${EXT}\OpenWithProgids" "${BUNDLEID}.${EXT}"
  DeleteRegKey SHCTX "Software\Classes\${BUNDLEID}.${EXT}"
!macroend

; Explorer reads the list again: SHCNE_ASSOCCHANGED, SHCNF_FLUSH.
!macro SPLICE_TELL_EXPLORER
  System::Call "shell32::SHChangeNotify(i 0x08000000, i 0x1000, p 0, p 0)"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro SPLICE_EACH_IMAGE_TYPE SPLICE_OFFER
  WriteRegStr SHCTX "Software\${BUNDLEID}\Capabilities" "ApplicationName" "${PRODUCTNAME}"
  WriteRegStr SHCTX "Software\${BUNDLEID}\Capabilities" "ApplicationDescription" "Screenshots and images you can mark up"
  WriteRegStr SHCTX "Software\RegisteredApplications" "${BUNDLEID}" "Software\${BUNDLEID}\Capabilities"
  !insertmacro SPLICE_TELL_EXPLORER
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; An update installs the next version at once. Withdrawing Splice in between
  ; could cost it the place of default program that the person gave it.
  ${If} $UpdateMode <> 1
    !insertmacro SPLICE_EACH_IMAGE_TYPE SPLICE_WITHDRAW
    DeleteRegValue SHCTX "Software\RegisteredApplications" "${BUNDLEID}"
    DeleteRegKey SHCTX "Software\${BUNDLEID}"
    !insertmacro SPLICE_TELL_EXPLORER
  ${EndIf}
!macroend
