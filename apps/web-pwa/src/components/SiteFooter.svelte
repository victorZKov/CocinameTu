<script lang="ts">
  import { COMPANY } from '@recetario/ui-shared';

  let { onGo }: { onGo: (path: string) => void } = $props();

  function follow(event: MouseEvent, path: string): void {
    event.preventDefault();
    onGo(path);
  }
</script>

<footer>
  <a href="/privacidad" onclick={(event) => follow(event, '/privacidad')}>Privacidad</a>
  <a href="/aviso-legal" onclick={(event) => follow(event, '/aviso-legal')}>Aviso legal</a>
  <a href="mailto:{COMPANY.email}">{COMPANY.email}</a>
  <span>CocinameTu, de Kovimatic</span>
</footer>

<style>
  footer {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.2rem 1.5rem;
    margin-block-start: 3rem;
    padding-block: 1rem 2rem;
    border-block-start: 1px solid var(--border-subtle);
    color: var(--text-secondary);
  }

  a {
    display: inline-flex;
    align-items: center;
    min-block-size: 3rem;
    max-inline-size: 100%;
    overflow-wrap: anywhere;
    color: var(--text-secondary);
  }
</style>
