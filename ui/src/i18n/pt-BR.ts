const ptBR: Record<string, string> = {
  // Main view - sections
  "section.monitors": "Monitores",
  "section.capture": "Captura",
  "section.output": "Saída",

  // Monitor info
  "monitor.none_detected": "Nenhum monitor detectado",
  "monitor.none_hint": "Tente reiniciar o app ou verifique as configurações de tela",
  "monitor.primary": "Principal",

  // Capture buttons
  "capture.full_screen": "Tela Inteira",
  "capture.capturing": "Capturando...",
  "capture.capturing_in": "Capturando em {0}s...",
  "capture.window": "Janela",
  "capture.region": "Região",
  "capture.control": "Controle",
  "capture.scroll": "Rolagem",
  "capture.pick_element": "Selecionar elemento",
  "capture.auto_scroll": "Rolagem automática",

  // Delay
  "delay.label": "Atraso",
  "delay.off": "Não",
  "delay.seconds": "{0}s de atraso",

  // Output summary
  "output.algorithm": "Algoritmo",
  "output.exposure": "Exposição",
  "output.format": "Formato",
  "output.directory": "Diretório",
  "output.clipboard": "Área de transferência",
  "output.on": "Sim",
  "output.off": "Não",

  // Open folder
  "action.open_screenshots_folder": "Abrir pasta de capturas",

  // Toast - success
  "toast.copied": "copiado",
  "toast.show": "Abrir",

  // Toast - error
  "toast.capture_failed": "Captura falhou",

  // Window picker
  "window_picker.title": "Captura de Janela",
  "window_picker.loading": "Carregando janelas...",
  "window_picker.no_windows": "Nenhuma janela encontrada",
  "window_picker.refresh": "Atualizar",

  // Settings view
  "settings.title": "Configurações",
  "settings.tone_mapping": "Tone Mapping",
  "settings.exposure": "Exposição",
  "settings.format": "Formato",
  "settings.quality": "Qualidade",
  "settings.output_dir": "Diretório de Saída",
  "settings.browse": "Procurar",
  "settings.copy_clipboard": "Copiar para área de transferência",
  "settings.launch_startup": "Iniciar com o Windows",
  "settings.close_tray": "Fechar para bandeja",
  "settings.crosshair": "Mira",
  "settings.magnifier": "Lupa",
  "settings.hotkeys": "Atalhos",
  "settings.hotkeys_updated": "Atalhos atualizados",
  "settings.save": "Salvar",
  "settings.language": "Idioma",

  // Hotkey labels
  "hotkey.full_screen": "Tela Inteira",
  "hotkey.window": "Janela",
  "hotkey.region": "Região",
  "hotkey.control": "Controle",
  "hotkey.scroll": "Rolagem",
  "hotkey.press": "Pressione...",
  "hotkey.none": "Nenhum",
  "hotkey.clear": "Limpar atalho",

  // Magnifier shapes
  "magnifier.square": "Quadrado",
  "magnifier.circle": "Círculo",

  // Algorithm options
  "algo.auto": "Auto (Inteligente)",
  "algo.reinhard": "Reinhard Extended",
  "algo.shoulder": "Shoulder",
  "algo.hable": "Hable (Uncharted 2)",
  "algo.aces": "ACES Filmic",
  "algo.agx": "AgX (Blender)",
  "algo.lilium": "Lilium BT.2446a (ITU)",
  "algo.linear": "Linear Clip (debug)",

  // Format options
  "format.png": "PNG",
  "format.jpeg": "JPEG",
  "format.webp_lossless": "WebP (sem perda)",
  "format.webp_lossy": "WebP (com perda)",
  "format.bmp": "BMP",
  "format.tiff": "TIFF",
  "format.exr": "EXR (HDR)",
  "format.jxr": "JPEG XR (HDR)",

  // Editor
  "editor.title": "Editor",
  "editor.algorithm": "Algoritmo",
  "editor.exposure": "Exposição",
  "editor.saturation": "Saturação",
  "editor.rotate": "Rotacionar",
  "editor.flip_h": "Espelhar H",
  "editor.flip_v": "Espelhar V",
  "editor.crop": "Cortar",
  "editor.reset": "Resetar",
  "editor.export": "Exportar",
  "editor.compare": "Comparar",
  "editor.close": "Fechar",
  "editor.loading": "Renderizando...",
  "editor.histogram": "Histograma",
  "editor.format": "Formato",
  "editor.quality": "Qualidade",

  // Capture destination
  "settings.destination": "Destino da Captura",
  "destination.file": "Arquivo",
  "destination.editor": "Editor",
  "destination.file_editor": "Arquivo + Editor",

  // Toast edit button
  "toast.edit": "Editar",

  // Error messages
  "error.capture_failed": "Captura falhou: {0}",
  "error.window_capture_failed": "Captura de janela falhou: {0}",
  "error.region_capture_failed": "Captura de região falhou: {0}",
  "error.control_capture_failed": "Captura de controle falhou: {0}",
  "error.scroll_capture_failed": "Captura de rolagem falhou: {0}",
  "error.settings_save_failed": "Falha ao salvar configurações: {0}",

  // Accessibility
  "a11y.settings_button": "Abrir configurações",
  "a11y.back_button": "Voltar",
  "a11y.refresh_button": "Atualizar lista de janelas",
  "a11y.monitor_select": "Selecionar monitor {0}",
  "a11y.monitor_selected": "Monitor {0} selecionado",
  "a11y.capture_delay": "Definir atraso de captura para {0}",
  "a11y.capture_fullscreen": "Capturar tela inteira",
  "a11y.capture_window": "Abrir seletor de janelas",
  "a11y.capture_region": "Capturar região",
  "a11y.capture_control": "Capturar controle de interface",
  "a11y.capture_scroll": "Capturar com rolagem",
  "a11y.capture_preset": "Capturar preset {0}",
  "a11y.delete_preset": "Excluir preset {0}",
  "a11y.open_folder": "Abrir pasta de capturas",
  "a11y.toast_dismiss": "Fechar notificação",
  "a11y.toast_show_file": "Mostrar arquivo no explorador",
  "a11y.tone_mapping_select": "Selecionar algoritmo de tone mapping",
  "a11y.exposure_slider": "Ajuste de exposição",
  "a11y.format_select": "Selecionar formato de saída",
  "a11y.quality_slider": "Qualidade de saída",
  "a11y.crosshair_slider": "Espessura da mira",
  "a11y.magnifier_shape": "Selecionar forma da lupa: {0}",
  "a11y.output_dir_input": "Caminho do diretório de saída",
  "a11y.browse_folder": "Procurar pasta de saída",
  "a11y.preset_name_input": "Nome para o preset de região",
  "a11y.save_preset": "Salvar preset de região",
  "a11y.skip_preset": "Pular salvamento do preset",
  "a11y.language_select": "Selecionar idioma",
  "a11y.high_contrast_toggle": "Alternar modo de alto contraste",
  "a11y.capture_result": "Capturada imagem {0}x{1} salva em {2}",
  "a11y.section_monitors": "Seção de monitores",
  "a11y.section_capture": "Seção de captura",
  "a11y.section_output": "Seção de configurações de saída",
  "a11y.section_saved_regions": "Seção de regiões salvas",
  "a11y.hotkey_record": "Gravar atalho para {0}",
  "a11y.hotkey_clear": "Limpar atalho para {0}",
  "settings.high_contrast": "Alto contraste",
};

export default ptBR;
