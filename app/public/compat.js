// Antes que la app: si no puede arrancar, lo dice en vez de dejar la página
// vacía. Va aparte y con sintaxis antigua (sirve hasta en Safari 12), porque un
// navegador viejo ni siquiera llega a leer el programa principal. Todo se queda
// en la pantalla: no envía nada.
(function () {
  'use strict';

  var agent = navigator.userAgent;
  // La misma comprobación que `ipad` e `iphone` en `src/lib/device.ts`, que un navegador
  // antiguo no puede cargar.
  var touchMac = /Macintosh/.test(agent) && navigator.maxTouchPoints > 1;
  var small = Math.min(screen.width, screen.height) < 600;
  var iphone = /iPhone|iPod/.test(agent) || (touchMac && small);
  var ipad = /iPad/.test(agent) || (touchMac && !small);

  function lookbehind() {
    try {
      // Como texto: escrita tal cual, este archivo tampoco se podría leer.
      return new RegExp('(?<!a)b', 'u').test('b');
    } catch (e) {
      return false;
    }
  }

  function wasm() {
    return typeof WebAssembly === 'object' && typeof WebAssembly.instantiate === 'function';
  }

  function opfs() {
    return !!navigator.storage && typeof navigator.storage.getDirectory === 'function';
  }

  // Solo cortan el paso las dos cosas sin las que es seguro que no arranca: el
  // programa no se puede leer sin la primera, ni el nodo sin la segunda. Lo
  // demás solo se cuenta: si de verdad falta, el nodo da su propio error, y una
  // comprobación equivocada no deja fuera a nadie.
  var canRead = lookbehind();
  var canRun = wasm();

  /**
   * En qué aparato y navegador estamos y qué falta, en una línea que se lea en
   * una captura. La usa también `App.svelte`.
   */
  window.friendzzAbout = function () {
    var names = [
      [/CriOS\/([\d.]+)/, 'Chrome'],
      [/EdgiOS\/([\d.]+)/, 'Edge'],
      [/FxiOS\/([\d.]+)/, 'Firefox'],
      [/Edg[A]?\/([\d.]+)/, 'Edge'],
      [/SamsungBrowser\/([\d.]+)/, 'Samsung'],
      [/Firefox\/([\d.]+)/, 'Firefox'],
      [/Chrome\/([\d.]+)/, 'Chrome'],
      [/Version\/([\d.]+).*Safari/, 'Safari'],
    ];
    var parts = [];
    var system = /(?:CPU OS|iPhone OS|Android) ([\d_.]+)/.exec(agent);
    var place = iphone ? 'iPhone' : ipad ? 'iPad' : /Android/.test(agent) ? 'Android' : '';
    if (place) parts.push(place + (system ? ' ' + system[1].replace(/_/g, '.') : ''));
    var browser = '';
    for (var i = 0; i < names.length && !browser; i++) {
      var found = names[i][0].exec(agent);
      if (found) browser = names[i][1] + ' ' + found[1];
    }
    parts.push(browser || agent.slice(0, 120));
    if (navigator.standalone === true) parts.push('app');
    var missing = [];
    if (!canRead) missing.push('RegExp');
    if (!canRun) missing.push('WebAssembly');
    if (!opfs()) missing.push('OPFS');
    if (missing.length) parts.push('✗ ' + missing.join(', '));
    return parts.join(' · ');
  };

  // El escritorio y el modo `?api` no usan el nodo del navegador.
  if ('__TAURI_INTERNALS__' in window || /[?&]api(=|&|$)/.test(location.search)) return;

  // 0 y 1: falta algo por ser antiguo (en iPad o iPhone y en los demás). 2: solo falta
  // WebAssembly. 3: el programa falló al cargar.
  var TEXTS = {
    es: [
      ['friendzz no puede abrirse en esta versión del navegador', 'Este iPad necesita iPadOS 16.4 o posterior. Actualízalo en Ajustes → General → Actualización de software y vuelve a entrar.'],
      ['friendzz no puede abrirse en esta versión del navegador', 'Actualiza el navegador y vuelve a entrar, o abre friendzz con Chrome o Edge en una computadora.'],
      ['friendzz no puede abrirse aquí', 'Este navegador tiene desactivado WebAssembly, y friendzz lo necesita. Suele pasar con el modo de aislamiento del iPad: se puede quitar solo para esta página en los ajustes del sitio web.'],
      ['friendzz no ha podido abrirse', 'Recarga la página. Si vuelve a pasar, haz una captura de esta pantalla.'],
    ],
    en: [
      ['friendzz can\'t open in this browser version', 'This iPad needs iPadOS 16.4 or later. Update it in Settings → General → Software Update, then come back.'],
      ['friendzz can\'t open in this browser version', 'Update your browser and come back, or open friendzz with Chrome or Edge on a computer.'],
      ['friendzz can\'t open here', 'This browser has WebAssembly turned off, and friendzz needs it. This usually happens with the iPad\'s Lockdown Mode: you can turn it off for this page only, in the website settings.'],
      ['friendzz couldn\'t open', 'Reload the page. If it happens again, take a screenshot of this screen.'],
    ],
    fr: [
      ['friendzz ne peut pas s\'ouvrir dans cette version du navigateur', 'Cet iPad a besoin d\'iPadOS 16.4 ou d\'une version ultérieure. Mettez-le à jour dans Réglages → Général → Mise à jour logicielle, puis revenez.'],
      ['friendzz ne peut pas s\'ouvrir dans cette version du navigateur', 'Mettez le navigateur à jour et revenez, ou ouvrez friendzz avec Chrome ou Edge sur un ordinateur.'],
      ['friendzz ne peut pas s\'ouvrir ici', 'WebAssembly est désactivé dans ce navigateur, et friendzz en a besoin. Cela arrive souvent avec le mode Isolement de l\'iPad : on peut le désactiver pour cette page seulement, dans les réglages du site web.'],
      ['friendzz n\'a pas pu s\'ouvrir', 'Rechargez la page. Si cela se reproduit, faites une capture de cet écran.'],
    ],
    de: [
      ['friendzz lässt sich in dieser Browserversion nicht öffnen', 'Dieses iPad braucht iPadOS 16.4 oder neuer. Aktualisiere es unter Einstellungen → Allgemein → Softwareupdate und komm dann zurück.'],
      ['friendzz lässt sich in dieser Browserversion nicht öffnen', 'Aktualisiere den Browser und komm zurück, oder öffne friendzz mit Chrome oder Edge auf einem Computer.'],
      ['friendzz lässt sich hier nicht öffnen', 'In diesem Browser ist WebAssembly ausgeschaltet, und friendzz braucht es. Das liegt oft am Blockierungsmodus des iPads: Er lässt sich in den Website-Einstellungen nur für diese Seite ausschalten.'],
      ['friendzz konnte nicht geöffnet werden', 'Lade die Seite neu. Wenn es wieder passiert, mach ein Bildschirmfoto von dieser Seite.'],
    ],
    pt: [
      ['O friendzz não pode ser aberto nesta versão do navegador', 'Este iPad precisa do iPadOS 16.4 ou posterior. Atualize-o em Ajustes → Geral → Atualização de Software e volte a entrar.'],
      ['O friendzz não pode ser aberto nesta versão do navegador', 'Atualize o navegador e volte a entrar, ou abra o friendzz com o Chrome ou o Edge em um computador.'],
      ['O friendzz não pode ser aberto aqui', 'Este navegador está com o WebAssembly desativado, e o friendzz precisa dele. Costuma acontecer com o Modo de Isolamento do iPad: dá para desativá-lo só para esta página, nos ajustes do site.'],
      ['Não foi possível abrir o friendzz', 'Recarregue a página. Se acontecer de novo, faça uma captura desta tela.'],
    ],
    it: [
      ['friendzz non può aprirsi in questa versione del browser', 'Questo iPad ha bisogno di iPadOS 16.4 o successivo. Aggiornalo in Impostazioni → Generali → Aggiornamento Software e torna qui.'],
      ['friendzz non può aprirsi in questa versione del browser', 'Aggiorna il browser e torna qui, oppure apri friendzz con Chrome o Edge su un computer.'],
      ['friendzz non può aprirsi qui', 'In questo browser WebAssembly è disattivato, e friendzz ne ha bisogno. Succede spesso con la modalità di isolamento dell\'iPad: si può disattivare solo per questa pagina, nelle impostazioni del sito web.'],
      ['Non è stato possibile aprire friendzz', 'Ricarica la pagina. Se succede di nuovo, fai uno screenshot di questa schermata.'],
    ],
  };

  function show(which, error) {
    // Como en `i18n.svelte.ts`: el primero del navegador que tengamos, o inglés.
    var tags = navigator.languages || [navigator.language || ''];
    var locale = 'en';
    for (var i = 0; i < tags.length; i++) {
      var id = String(tags[i]).toLowerCase().split('-')[0];
      if (Object.prototype.hasOwnProperty.call(TEXTS, id)) {
        locale = id;
        break;
      }
    }
    document.documentElement.lang = locale;

    var main = document.createElement('main');
    // `main.ts` lo quita si al final la app sí arranca.
    main.id = 'friendzz-compat';
    main.style.cssText =
      'box-sizing:border-box;height:100%;overflow:auto;display:flex;flex-direction:column;' +
      'align-items:center;justify-content:center;padding:var(--s-6);text-align:center';
    var title = document.createElement('h1');
    title.style.cssText = 'font-size:var(--t-xl);margin-bottom:var(--s-3)';
    title.textContent = TEXTS[locale][which][0];
    var text = document.createElement('p');
    text.style.cssText = 'max-width:46ch;font-size:var(--t-md)';
    // Escritos para el iPad: en un iPhone se dice su nombre.
    text.textContent = iphone
      ? TEXTS[locale][which][1].replace(/iPadOS/g, 'iOS').replace(/iPad/g, 'iPhone')
      : TEXTS[locale][which][1];
    var about = document.createElement('p');
    about.style.cssText = 'max-width:60ch;margin-top:var(--s-5);font-size:var(--t-sm);overflow-wrap:anywhere';
    about.textContent = window.friendzzAbout() + (error ? ' · ' + error : '');
    main.appendChild(title);
    main.appendChild(text);
    main.appendChild(about);
    document.getElementById('app').appendChild(main);
  }

  if (!canRead || !canRun) {
    document.documentElement.setAttribute('data-incompatible', '');
    show(canRead ? 2 : ipad || iphone ? 0 : 1);
    return;
  }

  // Lo que falle antes de que la app se ponga en pie. Un error suelto (de una
  // extensión, por ejemplo) no basta: solo se avisa si, pasado un rato desde
  // que cargó todo, la página sigue vacía.
  var first = '';
  function onError(e) {
    if (first) return;
    var from = e.target && (e.target.src || e.target.href);
    first = String(e.message || (from ? 'no carga ' + String(from).split('/').pop() : 'error')).slice(0, 200);
  }
  window.addEventListener('error', onError, true);
  window.addEventListener('load', function () {
    setTimeout(function () {
      window.removeEventListener('error', onError, true);
      if (first && !document.getElementById('app').firstElementChild) show(3, first);
    }, 3000);
  });
})();
