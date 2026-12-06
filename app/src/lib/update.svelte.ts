// Actualizaciones del programa: buscar, avisar e instalar.

import { tError } from './i18n.svelte';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { inTauri } from './api';

/** Cada cuánto se vuelve a mirar si hay versión nueva. */
const EVERY_MS = 6 * 60 * 60 * 1000;

class Updates {
  /** Versión instalada; vacía fuera de la app de escritorio. */
  current = $state('');
  /** Si este programa sabe actualizarse solo (versiones publicadas). */
  enabled = $state(false);
  available = $state<{ version: string; notes: string | null } | null>(null);
  checking = $state(false);
  installing = $state(false);
  /** Parte descargada, de 0 a 1; `null` si no se sabe el tamaño. */
  progress = $state<number | null>(null);
  error = $state<string | null>(null);
  /** Última búsqueda manual que terminó sin encontrar nada. */
  upToDate = $state(false);
  /** Versión cuyo aviso se cerró; vuelve a salir con la siguiente. */
  dismissed = $state<string | null>(null);

  async init() {
    if (!inTauri) return;
    try {
      const info = await invoke<{ version: string; updates: boolean }>('app_version');
      this.current = info.version;
      this.enabled = info.updates;
    } catch {
      return;
    }
    if (!this.enabled) return;
    void listen<{ done: number; total: number | null }>('update', (e) => {
      const { done, total } = e.payload;
      this.progress = total ? Math.min(1, done / total) : null;
    });
    void this.check();
    setInterval(() => void this.check(), EVERY_MS);
  }

  /** Busca una versión nueva. Con `manual`, los fallos se muestran. */
  async check(manual = false) {
    if (!this.enabled || this.checking || this.installing) return;
    this.checking = true;
    if (manual) {
      this.error = null;
      this.upToDate = false;
    }
    try {
      this.available = await invoke<{ version: string; notes: string | null } | null>(
        'update_check',
      );
      if (manual) {
        this.upToDate = !this.available;
        this.dismissed = null;
      }
    } catch (e) {
      // Sin conexión es lo normal: solo se cuenta si lo pidió el usuario.
      if (manual) this.error = tError(String(e));
    } finally {
      this.checking = false;
    }
  }

  /** Descarga, instala y reinicia. Si sale bien, la app se cierra aquí. */
  async install() {
    if (this.installing) return;
    this.installing = true;
    this.progress = 0;
    this.error = null;
    try {
      await invoke('update_install');
    } catch (e) {
      this.error = tError(String(e));
      this.installing = false;
    }
  }
}

export const updates = new Updates();
