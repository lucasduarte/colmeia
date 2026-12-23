; Quem já instalou uma versão só em português também escolhe a língua.
!define MUI_LANGDLL_ALWAYSSHOW

; Com um assistente de IA aberto no console, o programa que o liga à Colmeia está em uso e não daria para trocá-lo.
!macro NSIS_HOOK_PREINSTALL
  !insertmacro CheckIfAppIsRunning "$INSTDIR\colmeia-console.exe" "${PRODUCTNAME}"
!macroend
!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro CheckIfAppIsRunning "$INSTDIR\colmeia-console.exe" "${PRODUCTNAME}"
!macroend

; Se a pessoa pôs a Colmeia na lista de navegadores do Windows, a desinstalação a tira de lá: senão ficaria uma
; opção que abre um programa que não existe mais. As chaves são as de crates/core/src/links.rs.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegKey HKCU "Software\Clients\StartMenuInternet\Colmeia"
    DeleteRegKey HKCU "Software\Classes\ColmeiaURL"
    DeleteRegValue HKCU "Software\RegisteredApplications" "Colmeia"
  ${EndIf}
!macroend
