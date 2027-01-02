import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

/** Llama a `open` con la invitación que abrió la aplicación y con las que lleguen estando abierta. */
export function onInviteLink(open: (link: string) => void): () => void {
  let stopped = false;
  let last = '';
  let lastAt = 0;

  function receive(urls: (string | null)[] | null): void {
    const link = urls?.find((url) => url !== null);
    if (stopped || !link) return;
    // Al arrancar, el mismo enlace puede llegar como inicial y como aviso.
    if (link === last && Date.now() - lastAt < 2000) return;
    last = link;
    lastAt = Date.now();
    open(link);
  }

  const listening = listen<(string | null)[]>('deep-link://new-url', ({ payload }) =>
    receive(payload),
  );
  void listening
    .then(() => invoke<string[] | null>('plugin:deep-link|get_current'))
    .then(receive)
    .catch((err: unknown) => console.error('enlaces que abren la aplicación:', err));

  return () => {
    stopped = true;
    void listening.then((stop) => stop()).catch(() => undefined);
  };
}
