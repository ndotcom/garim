### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The Settings screen (docs/ui-spec.md section 7). One message per
# identifier in `window::settings_view::SETTINGS_IDS`. English is the
# source and the fallback language.

# draft (A4-6): not yet confirmed by the maintainer
settings-title = Configurações
# draft (camera picker): not yet confirmed by the maintainer
settings-camera = Câmera
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default = Câmera padrão
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default-named = Câmera padrão ({ $name })
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-absent = { $name } · não conectada
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-unnamed = Câmera sem nome
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-note-in-use = A câmera em uso muda depois que o app de vídeo se desconecta.
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost = Quando nenhum rosto é encontrado
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-blur = Desfocar a imagem inteira
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-cover = Desligar o vídeo
# draft (F3): not yet confirmed by the maintainer
settings-face-lost-freeze = Congelar na última cena
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-as-is = Mostrar como está
# draft (covering off): not yet confirmed by the maintainer
settings-face-lost-off-note = Não usado com a cobertura em “Nenhuma”
# draft (face-lost lines): not yet confirmed by the maintainer
settings-blur-detail = Quando nenhum rosto é encontrado, a imagem inteira é fortemente desfocada.
# draft (face-lost lines): not yet confirmed by the maintainer
settings-cover-detail = Quando nenhum rosto é encontrado, a imagem inteira fica preta.
# draft (F3): not yet confirmed by the maintainer
settings-freeze-detail = Quando o rosto não pode ser coberto, por exemplo, de perfil, a imagem fica parada na última cena coberta.
# draft (A4-6): not yet confirmed by the maintainer
settings-as-is-detail = Mesmo quando nenhum rosto é encontrado, a imagem sai como está, sem cobertura.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-title = Mostrar a imagem como está quando nenhum rosto for encontrado?
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-body = Enquanto nenhum rosto for encontrado, a imagem sem cobertura vai como está para o app de reunião.
# draft (windows, not shown): not yet confirmed by the maintainer
confirm-as-is-body-windows = { confirm-as-is-body } Enquanto a janela do Garim estiver minimizada, fechada (com o Garim na bandeja do sistema) ou mostrando Configurações, Ajuda ou uma tela aberta a partir de Configurações, esta opção não é usada: pouco depois, é usado “Desfocar a imagem inteira” em vez dela.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-keep = Manter coberto
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-show = Mostrar como está
# draft (A4-6): not yet confirmed by the maintainer
settings-margin = Tamanho da cobertura
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-generous = Folgado
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-snug = Justo
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-very-generous = Bem folgado
settings-language = Language
# draft (A4-6): not yet confirmed by the maintainer
settings-language-system = Seguir o idioma do sistema
# Each language by its own name, the same text in every locale: names, not
# translations.
language-name-en = English
language-name-ko = 한국어
language-name-de = Deutsch
language-name-es = Español
language-name-fr = Français
language-name-pt-br = Português (Brasil)
language-name-id = Bahasa Indonesia
language-name-pl = Polski
language-name-tr = Türkçe
language-name-ru = Русский
language-name-uk = Українська
language-name-vi = Tiếng Việt
# draft (A4-6): not yet confirmed by the maintainer
settings-language-note = Muda na próxima vez que o Garim for aberto.
# 자동 업데이트 (ADR-0029), shown on macOS and Windows (not on Linux).
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update = Atualizações automáticas
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-on = Ativadas
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-off = Desativadas
# Under the group, on Windows only: how Garim updates by itself there.
# draft (update on Windows): not yet confirmed by the maintainer
settings-auto-update-windows = O Garim baixa novas versões sozinho. Quando você abre a janela dele, ele avisa e depois pede ao Windows para instalar.
# The first of the list's last four rows, and the title of the screen it
# opens; the other three are named in about.ftl.
# draft (U4a): not yet confirmed by the maintainer
settings-story = A história por trás do Garim
