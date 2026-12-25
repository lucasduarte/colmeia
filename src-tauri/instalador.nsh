; Quem já instalou uma versão só em português também escolhe a língua.
!define MUI_LANGDLL_ALWAYSSHOW

; Com um assistente de IA aberto no console, o programa que o liga à Colmeia está em uso e não daria para trocá-lo.
!macro NSIS_HOOK_PREINSTALL
  !insertmacro CheckIfAppIsRunning "$INSTDIR\colmeia-console.exe" "${PRODUCTNAME}"
!macroend
!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro CheckIfAppIsRunning "$INSTDIR\colmeia-console.exe" "${PRODUCTNAME}"
!macroend

; Quando só o desenho do ícone muda, a barra de tarefas continua mostrando o antigo, que guardou na memória. Isto a faz reler.
!macro NSIS_HOOK_POSTINSTALL
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0x1000, p 0, p 0)'
!macroend

; Numa atualização, o Tauri marca "Desinstalar antes de instalar", e quem só seguisse em frente perderia os atalhos e o ícone fixado na barra.
; Isto deixa marcada a opção de não desinstalar.
!define MUI_CUSTOMFUNCTION_GUIINIT PreferUpdate
!macro NSIS_HOOK_PREFINISHPAGE
  Function PreferUpdate
    ReadRegStr $0 SHCTX "${UNINSTKEY}" "DisplayVersion"
    nsis_tauri_utils::SemverCompare "${VERSION}" $0
    Pop $0
    ${If} $0 = 1
      StrCpy $ReinstallPageCheck 2
    ${EndIf}
  FunctionEnd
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
