(function () {
  'use strict';

  // 1. Tema claro / oscuro persistente
  var htmlEl = document.documentElement;
  var themeToggle = document.getElementById('theme-toggle');
  var sunIcon = document.getElementById('theme-icon-sun');
  var moonIcon = document.getElementById('theme-icon-moon');

  function applyTheme(theme) {
    htmlEl.setAttribute('data-theme', theme);
    var isDark = theme === 'dark';
    if (sunIcon && moonIcon) {
      sunIcon.hidden = !isDark;
      moonIcon.hidden = isDark;
    }
    var metaTheme = document.querySelector('meta[name="theme-color"]');
    if (metaTheme) {
      metaTheme.setAttribute('content', isDark ? '#0b141a' : '#f6f7f5');
    }
  }

  var savedTheme = null;
  try {
    savedTheme = localStorage.getItem('whatfast-theme');
  } catch (_) {}
  if (savedTheme === 'light' || savedTheme === 'dark') {
    applyTheme(savedTheme);
  } else if (window.matchMedia && window.matchMedia('(prefers-color-scheme: light)').matches) {
    applyTheme('light');
  } else {
    applyTheme('dark');
  }

  if (themeToggle) {
    themeToggle.addEventListener('click', function () {
      var next = htmlEl.getAttribute('data-theme') === 'light' ? 'dark' : 'light';
      applyTheme(next);
      try {
        localStorage.setItem('whatfast-theme', next);
      } catch (_) {}
    });
  }

  // Menú móvil
  var mobileBtn = document.getElementById('mobile-menu-btn');
  var mobileDrawer = document.getElementById('mobile-drawer');
  if (mobileBtn && mobileDrawer) {
    mobileBtn.addEventListener('click', function () {
      var open = mobileDrawer.classList.toggle('is-open');
      mobileBtn.setAttribute('aria-expanded', open ? 'true' : 'false');
    });
    mobileDrawer.querySelectorAll('a').forEach(function (a) {
      a.addEventListener('click', function () {
        mobileDrawer.classList.remove('is-open');
        mobileBtn.setAttribute('aria-expanded', 'false');
      });
    });
  }

  // 2. Detección inteligente de SO + actualización en vivo desde GitHub Releases
  var OS_CONFIG = {
    windows: {
      label: 'Descargar para Windows (.exe)',
      href: 'https://github.com/Owning01/whatfast-rs/releases/latest/download/whatfast-setup.exe'
    },
    linux: {
      label: 'Descargar para Linux (.tar.gz)',
      href: 'https://github.com/Owning01/whatfast-rs/releases/latest/download/whatfast-linux.tar.gz'
    },
    macos: {
      label: 'Descargar para macOS (.zip)',
      href: 'https://github.com/Owning01/whatfast-rs/releases/latest/download/whatfast-macos-arm64.zip'
    }
  };

  function detectOS() {
    var ua = (navigator.userAgent || '').toLowerCase();
    if (ua.indexOf('mac') !== -1) return 'macos';
    if (ua.indexOf('linux') !== -1 && ua.indexOf('android') === -1) return 'linux';
    return 'windows';
  }

  var detectedOS = detectOS();
  var heroDl = document.getElementById('hero-primary-dl');
  var heroDlLabel = document.getElementById('hero-primary-label');
  if (heroDl && heroDlLabel && OS_CONFIG[detectedOS]) {
    heroDl.href = OS_CONFIG[detectedOS].href;
    heroDlLabel.textContent = OS_CONFIG[detectedOS].label;
  }

  var osTabs = document.querySelectorAll('[data-os-tab]');
  var osPanels = document.querySelectorAll('[data-os-panel]');
  function selectOS(os) {
    osTabs.forEach(function (tab) {
      var active = tab.getAttribute('data-os-tab') === os;
      tab.classList.toggle('is-active', active);
      tab.setAttribute('aria-selected', active ? 'true' : 'false');
    });
    osPanels.forEach(function (panel) {
      panel.hidden = panel.getAttribute('data-os-panel') !== os;
    });
  }
  selectOS(detectedOS);
  osTabs.forEach(function (tab) {
    tab.addEventListener('click', function () {
      selectOS(tab.getAttribute('data-os-tab'));
    });
  });

  function formatMB(bytes) {
    if (!bytes || bytes <= 0) return '';
    return '(' + (bytes / (1024 * 1024)).toFixed(1).replace('.', ',') + ' MB)';
  }

  fetch('https://api.github.com/repos/Owning01/whatfast-rs/releases/latest', {
    headers: { Accept: 'application/vnd.github+json' }
  })
    .then(function (res) {
      return res.ok ? res.json() : null;
    })
    .then(function (release) {
      if (!release || !release.tag_name) return;
      var tag = release.tag_name;
      var navBadge = document.getElementById('nav-version-badge');
      var pillText = document.getElementById('release-pill-text');
      var dlVersion = document.getElementById('dl-version-label');
      var dlDate = document.getElementById('dl-date-label');

      if (navBadge) navBadge.textContent = tag;
      if (pillText) pillText.textContent = tag + ' · 100% Rust nativo · Windows, Linux y macOS';
      if (dlVersion) dlVersion.textContent = tag;
      if (dlDate && release.published_at) {
        var date = new Date(release.published_at);
        if (!isNaN(date.getTime())) {
          dlDate.textContent =
            'Publicado el ' +
            date.toLocaleDateString('es-AR', {
              day: 'numeric',
              month: 'short',
              year: 'numeric'
            });
        }
      }
      if (Array.isArray(release.assets)) {
        var byName = {};
        release.assets.forEach(function (asset) {
          byName[asset.name] = asset.size;
        });
        document.querySelectorAll('[data-asset-size]').forEach(function (el) {
          var size = byName[el.getAttribute('data-asset-size')];
          if (size) el.textContent = formatMB(size);
        });
      }
    })
    .catch(function () {});

  // 3. Recorrido interactivo sobre capturas reales
  var RAIL = [
    { l: 0.4, t: 2.2, w: 3.4, h: 4.2, to: 'lista', label: 'Ir a los chats' },
    { l: 0.4, t: 11.9, w: 3.4, h: 4.5, to: 'estados', label: 'Ir a los estados' },
    { l: 0.4, t: 17.6, w: 3.4, h: 4.5, to: 'canales', label: 'Ir a los canales' },
    { l: 0.4, t: 83.7, w: 3.4, h: 4.3, to: 'archivados', label: 'Ir a los archivados' },
    { l: 0.4, t: 93.9, w: 3.4, h: 4.3, to: 'ajustes', label: 'Abrir los ajustes' }
  ];

  var VIEWS = {
    lista: {
      img: './assets/01-lista-de-chats.png',
      name: 'Lista de chats',
      hint: 'Hacé clic en un chat para abrirlo, o con el botón derecho para ver sus opciones.',
      zones: [
        { l: 27.8, t: 12.2, w: 3.4, h: 4.2, to: 'filtros', label: 'Abrir los filtros' },
        { l: 4, t: 19, w: 32, h: 7.8, to: 'conversacion', ctx: 'menu-fila', label: 'Abrir la conversación' },
        { l: 4, t: 28.2, w: 32, h: 7.6, to: 'conversacion', label: 'Abrir la conversación' },
        { l: 4, t: 37.4, w: 32, h: 7.6, to: 'conversacion', label: 'Abrir la conversación' }
      ]
    },
    filtros: {
      img: './assets/01-menu-de-filtros.png',
      name: 'Menú de filtros',
      hint: 'Elegí un filtro: Todos, No leídos, Favoritos, Grupos o Archivados.',
      back: 'lista',
      zones: [
        { l: 29.4, t: 15, w: 17.4, h: 2.7, to: 'lista', label: 'Ver todos los chats' },
        { l: 29.4, t: 20.3, w: 17.4, h: 2.7, to: 'lista', label: 'Ver los chats sin leer' },
        { l: 29.4, t: 25.6, w: 17.4, h: 2.7, to: 'lista', label: 'Ver los favoritos' },
        { l: 29.4, t: 30.8, w: 17.4, h: 2.7, to: 'filtro-grupos', label: 'Ver los grupos' },
        { l: 29.4, t: 36.1, w: 17.4, h: 2.7, to: 'archivados', label: 'Ver los archivados' },
        { l: 3, t: 10, w: 25, h: 80, to: 'lista', label: 'Cerrar el menú' }
      ]
    },
    'filtro-grupos': {
      img: './assets/01-filtro-de-grupos.png',
      name: 'Filtro de grupos',
      hint: 'La lista muestra solo los grupos. Hacé clic en uno para abrirlo.',
      back: 'lista',
      zones: [
        { l: 27.8, t: 12.2, w: 3.4, h: 4.2, to: 'filtros', label: 'Cambiar de filtro' },
        { l: 4, t: 19, w: 32, h: 7.8, to: 'conversacion', label: 'Abrir el grupo' },
        { l: 4, t: 28.2, w: 32, h: 7.6, to: 'conversacion', label: 'Abrir el grupo' }
      ]
    },
    conversacion: {
      img: './assets/02-conversacion.png',
      name: 'Conversación',
      hint: 'Tocá la cabecera para ver la ficha del grupo, o el clip y emoji abajo.',
      back: 'lista',
      zones: [
        { l: 38.5, t: 3.5, w: 44, h: 9.5, to: 'info-grupo', label: 'Ver la información del grupo' },
        { l: 38.3, t: 93, w: 4.3, h: 6, to: 'adjuntos', label: 'Adjuntar un archivo' },
        { l: 42.3, t: 93, w: 4.3, h: 6, to: 'emojis', label: 'Abrir los emojis' }
      ]
    },
    adjuntos: {
      img: './assets/12-adjuntos.png',
      name: 'Menú de adjuntos',
      hint: 'Mandá documentos, videos, audios, fotos, encuestas o stickers.',
      back: 'conversacion',
      zones: [
        { l: 3, t: 10, w: 26, h: 80, to: 'conversacion', label: 'Cerrar el menú' },
        { l: 60, t: 13, w: 39, h: 77, to: 'conversacion', label: 'Cerrar el menú' }
      ]
    },
    emojis: {
      img: './assets/08-panel-de-emojis.png',
      name: 'Panel de emojis',
      hint: 'Buscá emojis por nombre o cambiá entre emoji, GIF y sticker.',
      back: 'conversacion',
      zones: [
        { l: 3, t: 10, w: 26, h: 80, to: 'conversacion', label: 'Cerrar el panel' },
        { l: 39.5, t: 13, w: 60, h: 24, to: 'conversacion', label: 'Cerrar el panel' }
      ]
    },
    estados: {
      img: './assets/04-estados.png',
      name: 'Estados',
      hint: 'Las historias de tus contactos duran 24 horas y arrancan en silencio.',
      back: 'lista',
      zones: []
    },
    canales: {
      img: './assets/05-canales.png',
      name: 'Canales',
      hint: 'Los canales que seguís y los que podés descubrir con un clic.',
      back: 'lista',
      zones: [{ l: 29, t: 37, w: 7, h: 6, to: 'canales', label: 'Seguir un canal' }]
    },
    archivados: {
      img: './assets/06-archivados.png',
      name: 'Archivados',
      hint: 'Los chats guardados aparte para mantener tu bandeja despejada.',
      back: 'lista',
      zones: []
    },
    'menu-fila': {
      img: './assets/07-menu-contextual.png',
      name: 'Menú del chat',
      hint: 'Fijar, silenciar, archivar, vaciar o eliminar con confirmación.',
      back: 'lista',
      zones: [{ l: 3, t: 24, w: 40, h: 60, to: 'lista', label: 'Cerrar el menú' }]
    },
    'info-grupo': {
      img: './assets/11-info-grupo.png',
      name: 'Info del grupo',
      hint: 'Descripción, permisos, vaciar o salir del grupo y lista de miembros.',
      back: 'conversacion',
      zones: [
        { l: 39, t: 10, w: 27, h: 80, to: 'conversacion', label: 'Volver a la conversación' },
        { l: 68, t: 73, w: 31, h: 25, to: 'info-contacto', label: 'Ver perfil de un miembro' },
        { l: 96, t: 1.2, w: 4, h: 4.6, to: 'conversacion', label: 'Cerrar ficha' }
      ]
    },
    'info-contacto': {
      img: './assets/10-info-contacto.png',
      name: 'Info del contacto',
      hint: 'Teléfono, estado, silenciar, vaciar y eliminar conversación.',
      back: 'conversacion',
      zones: [
        { l: 39, t: 10, w: 27, h: 80, to: 'conversacion', label: 'Volver a la conversación' },
        { l: 96, t: 1.2, w: 4, h: 4.6, to: 'conversacion', label: 'Cerrar ficha' }
      ]
    },
    ajustes: {
      img: './assets/08-ajustes.png',
      name: 'Ajustes oscuro',
      hint: 'Escala de interfaz, idioma, fondos de chat, respuestas automáticas y tema.',
      back: 'lista',
      zones: [
        { l: 35.2, t: 3.2, w: 3.4, h: 4.4, to: 'lista', label: 'Cerrar los ajustes' },
        { l: 9.6, t: 47.5, w: 29, h: 7, to: 'ajustes-claro', label: 'Probar el tema claro' }
      ]
    },
    'ajustes-claro': {
      img: './assets/09-ajustes-claro.png',
      name: 'Ajustes claro',
      hint: 'El mismo panel con el tema claro. Tocá WhatsApp Dark para volver.',
      back: 'lista',
      zones: [
        { l: 35.2, t: 3.2, w: 3.4, h: 4.4, to: 'lista', label: 'Cerrar los ajustes' },
        { l: 9.6, t: 40.5, w: 29, h: 5.7, to: 'ajustes', label: 'Volver al tema oscuro' }
      ]
    }
  };

  var pillOrder = [
    'lista',
    'conversacion',
    'filtros',
    'menu-fila',
    'adjuntos',
    'emojis',
    'estados',
    'canales',
    'info-grupo',
    'ajustes',
    'ajustes-claro'
  ];

  var activeScreenshot = document.getElementById('active-screenshot');
  var activeViewLabel = document.getElementById('active-view-label');
  var windowViewName = document.getElementById('window-view-name');
  var viewerHint = document.getElementById('viewer-hint');
  var viewerBack = document.getElementById('viewer-back');
  var viewerZones = document.getElementById('viewer-zones');
  var viewerFrame = document.getElementById('viewer-frame');
  var toggleZonesBtn = document.getElementById('toggle-zones');
  var viewPills = document.querySelectorAll('.view-pill');
  var currentView = 'lista';

  function render(id) {
    var view = VIEWS[id] || VIEWS.lista;
    currentView = VIEWS[id] ? id : 'lista';

    activeScreenshot.src = view.img;
    activeScreenshot.alt = 'Captura de ' + view.name + ' en Whatfast';
    activeViewLabel.textContent = view.name;
    windowViewName.textContent = '— ' + view.name;
    viewerHint.textContent = view.hint;
    viewerBack.hidden = !view.back;
    viewerBack.setAttribute('data-to', view.back || '');

    viewPills.forEach(function (pill) {
      pill.classList.toggle('is-active', pill.getAttribute('data-view') === currentView);
    });

    viewerZones.innerHTML = '';
    RAIL.concat(view.zones || []).forEach(function (zone) {
      var button = document.createElement('button');
      button.type = 'button';
      button.className = 'hotspot';
      button.style.left = zone.l + '%';
      button.style.top = zone.t + '%';
      button.style.width = zone.w + '%';
      button.style.height = zone.h + '%';
      button.setAttribute('aria-label', zone.label);
      button.title = zone.label;
      button.addEventListener('click', function () {
        render(zone.to);
      });
      if (zone.ctx) {
        button.addEventListener('contextmenu', function (event) {
          event.preventDefault();
          render(zone.ctx);
        });
      }
      viewerZones.appendChild(button);
    });
  }

  viewPills.forEach(function (pill) {
    pill.addEventListener('click', function () {
      render(pill.getAttribute('data-view'));
    });
  });

  if (toggleZonesBtn && viewerFrame) {
    toggleZonesBtn.addEventListener('click', function () {
      var on = viewerFrame.classList.toggle('show-zones');
      toggleZonesBtn.setAttribute('aria-pressed', on ? 'true' : 'false');
    });
  }

  viewerBack.addEventListener('click', function () {
    render(viewerBack.getAttribute('data-to') || 'lista');
  });

  document.addEventListener('keydown', function (event) {
    if (event.target && /input|textarea|select/i.test(event.target.tagName)) return;
    if (event.key === 'Escape' && VIEWS[currentView] && VIEWS[currentView].back) {
      render(VIEWS[currentView].back);
    } else if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
      var idx = pillOrder.indexOf(currentView);
      if (idx === -1) return;
      var next =
        event.key === 'ArrowRight'
          ? (idx + 1) % pillOrder.length
          : (idx - 1 + pillOrder.length) % pillOrder.length;
      render(pillOrder[next]);
    }
  });

  function preloadViews() {
    Object.keys(VIEWS).forEach(function (key) {
      var image = new Image();
      image.src = VIEWS[key].img;
    });
  }
  if ('requestIdleCallback' in window) {
    window.requestIdleCallback(preloadViews, { timeout: 3000 });
  } else {
    window.addEventListener('load', preloadViews);
  }

  render('lista');

  // 4. Abrir detalles técnicos al navegar por hash
  var devDetails = document.getElementById('detalles-tecnicos');
  if (devDetails) {
    document.querySelectorAll('a[href="#detalles-tecnicos"]').forEach(function (link) {
      link.addEventListener('click', function (event) {
        event.preventDefault();
        devDetails.open = true;
        devDetails.scrollIntoView({ behavior: 'smooth', block: 'start' });
      });
    });
    if (window.location.hash === '#detalles-tecnicos') {
      devDetails.open = true;
    }
  }

  // 5. Comparador de rendimiento interactivo
  var benchmarkData = {
    'whatfast-nativo': {
      ramBase: 92.3,
      ramPer1k: 1.2,
      js: '0 KB',
      jsPct: 2,
      time: '0,84 s',
      timePct: 18,
      size: '36,1 MB',
      sizePct: 24,
      note: '60,7 MB interfaz + 31,6 MB sidecar en reposo. Cero motor web.'
    },
    'whatfast-webview': {
      ramBase: 432.0,
      ramPer1k: 8.5,
      js: '411 KB',
      jsPct: 35,
      time: '1,16 s',
      timePct: 28,
      size: '33,1 MB',
      sizePct: 22,
      note: 'Usa WebView2 de Windows. 366,8 MB consumidos por el render web.'
    },
    'whatsapp-web': {
      ramBase: 690.0,
      ramPer1k: 24.0,
      js: '5.948 KB',
      jsPct: 88,
      time: '4,20 s',
      timePct: 75,
      size: 'Página Web',
      sizePct: 10,
      note: 'Medido en navegador con heap de JavaScript elevado.'
    },
    'whatsapp-desktop': {
      ramBase: 830.0,
      ramPer1k: 28.0,
      js: '~80 MB',
      jsPct: 100,
      time: '5,10 s',
      timePct: 95,
      size: '~150 MB',
      sizePct: 100,
      note: 'Embebido con Electron y Chromium completo en segundo plano.'
    }
  };

  var selectedApp = 'whatfast-nativo';
  var appButtons = document.querySelectorAll('.app-toggle-btn');
  var chatSlider = document.getElementById('chat-count-slider');
  var chatDisplay = document.getElementById('chat-count-display');
  var bRamVal = document.getElementById('b-ram-val');
  var bRamBar = document.getElementById('b-ram-bar');
  var bRamNote = document.getElementById('b-ram-note');
  var bJsVal = document.getElementById('b-js-val');
  var bJsBar = document.getElementById('b-js-bar');
  var bTimeVal = document.getElementById('b-time-val');
  var bTimeBar = document.getElementById('b-time-bar');
  var bSizeVal = document.getElementById('b-size-val');
  var bSizeBar = document.getElementById('b-size-bar');

  function updateBenchmark() {
    var chats = parseInt(chatSlider.value, 10);
    chatDisplay.textContent = chats.toLocaleString('es-ES') + ' chats';

    var data = benchmarkData[selectedApp];
    var ramNumber = data.ramBase + (chats / 1000) * data.ramPer1k;
    var ramFormatted = ramNumber.toFixed(1).replace('.', ',');
    var ramPct = Math.min(Math.round((ramNumber / 1100) * 100), 100);

    bRamVal.textContent = ramFormatted + ' MB';
    bRamBar.style.width = ramPct + '%';
    bRamNote.textContent = data.note;

    bJsVal.textContent = data.js;
    bJsBar.style.width = data.jsPct + '%';
    bTimeVal.textContent = data.time;
    bTimeBar.style.width = data.timePct + '%';
    bSizeVal.textContent = data.size;
    bSizeBar.style.width = data.sizePct + '%';

    if (ramNumber < 150) {
      bRamBar.className = 'progress-fill fill-green';
    } else if (ramNumber < 500) {
      bRamBar.className = 'progress-fill fill-blue';
    } else if (ramNumber < 750) {
      bRamBar.className = 'progress-fill fill-amber';
    } else {
      bRamBar.className = 'progress-fill fill-red';
    }
  }

  appButtons.forEach(function (button) {
    button.addEventListener('click', function () {
      appButtons.forEach(function (b) {
        b.classList.remove('is-selected');
      });
      button.classList.add('is-selected');
      selectedApp = button.getAttribute('data-app');
      updateBenchmark();
    });
  });

  if (chatSlider) {
    chatSlider.addEventListener('input', updateBenchmark);
    updateBenchmark();
  }

  // 6. Snippets de desarrollador
  var devTabs = document.querySelectorAll('.dev-tab');
  var terminalCode = document.getElementById('terminal-code-content');
  var btnCopy = document.getElementById('btn-copy-code');
  var copyLabel = document.getElementById('copy-label');

  var codeSnippets = {
    install:
      '# Descargar el paquete portable y descomprimirlo en %LOCALAPPDATA%\\Programs\\Whatfast\n$zip = "$env:TEMP\\whatfast.zip"\nInvoke-WebRequest https://github.com/Owning01/whatfast-rs/releases/latest/download/whatfast-windows.zip -OutFile $zip\nExpand-Archive $zip -DestinationPath "$env:LOCALAPPDATA\\Programs\\Whatfast" -Force',
    cargo:
      '# Clonar y compilar la interfaz GPUI + sidecar Rust en release\ngit clone https://github.com/Owning01/whatfast-rs\ncd whatfast-rs\ncargo build --release -p whatfast-ui -p whatfast-wa',
    demo:
      '# Ejecutar el backend simulado de prueba (sin escanear QR ni cuenta real)\ndist\\whatfast.exe --fake-backend'
  };

  var currentSnippet = codeSnippets.install;

  devTabs.forEach(function (tab) {
    tab.addEventListener('click', function () {
      devTabs.forEach(function (t) {
        t.classList.remove('is-active');
      });
      tab.classList.add('is-active');
      currentSnippet = codeSnippets[tab.getAttribute('data-code')];
      terminalCode.textContent = currentSnippet;
    });
  });

  if (btnCopy) {
    btnCopy.addEventListener('click', function () {
      navigator.clipboard
        .writeText(currentSnippet)
        .then(function () {
          copyLabel.textContent = '¡Copiado!';
          setTimeout(function () {
            copyLabel.textContent = 'Copiar';
          }, 2000);
        })
        .catch(function () {
          copyLabel.textContent = 'Error';
        });
    });
  }
})();
