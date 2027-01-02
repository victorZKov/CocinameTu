<script lang="ts" module>
  const paths = {
    home: 'M4 11.5 12 4.5l8 7M6 10v9.5h12V10M10 19.5v-5h4v5',
    recipes: 'M5 6h14M5 12h14M5 18h14',
    book: 'M12 6.5C10 5 7 4.5 4 5v13.5c3-.5 6 0 8 1.5 2-1.500 5-2 8-1.500V5c-3-.5-6 0-8 1.500ZM12 6.500V20',
    settings: 'M4 7h9M17 7h3M4 17h3M11 17h9M15 4.500v5M9 14.500v5',
    camera: 'M4 8h3.500L9 5.500h6L16.500 8H20v11H4ZM12 16.500a3.300 3.300 0 1 0 0-6.600 3.300 3.300 0 0 0 0 6.600Z',
    mic: 'M12 14.500a3 3 0 0 0 3-3v-5a3 3 0 0 0-6 0v5a3 3 0 0 0 3 3ZM6 11.500a6 6 0 0 0 12 0M12 17.500V21M9 21h6',
    write: 'M5 19l1-4L16.500 4.500l3 3L9 18ZM14.500 6.500l3 3',
    web: 'M12 20.500a8.500 8.500 0 1 0 0-17 8.500 8.500 0 0 0 0 17ZM3.500 12h17M12 3.500c5 5 5 12 0 17M12 3.500c-5 5-5 12 0 17',
    paste: 'M9 5H6v15h12V5h-3M9 3.500h6V7H9ZM9 12h6M9 16h4',
    inbox: 'M12 4v10M8 10.500l4 4 4-4M4 15v5h16v-5',
    send: 'M20 4 3.500 11l6.500 3 3 6.500ZM10 14l4.500-4.500',
    trash: 'M5 7h14M9.500 7V4.500h5V7M7 7l1 13h8l1-13M10.500 11v5M13.500 11v5',
    search: 'M11 17.500a6.500 6.500 0 1 0 0-13 6.500 6.500 0 0 0 0 13ZM16 16l4.500 4.500',
    arrow: 'M9.500 5.500 16 12l-6.500 6.500',
    back: 'M14.500 5.500 8 12l6.500 6.500',
    copy: 'M4 7.500V19h16V7.500ZM3.500 4.500h17v3h-17ZM10 11.500h4',
    computer: 'M4 5h16v11H4ZM9 20h6M12 16v4',
    plus: 'M12 5v14M5 12h14',
    minus: 'M5 12h14',
    code: 'M4 4h6v6H4ZM14 4h6v6h-6ZM4 14h6v6H4ZM14 14h2v2h-2ZM18 18h2v2h-2ZM18 14h2M14 20v-2',
    lock: 'M6 11h12v9H6ZM8.5 11V8a3.5 3.5 0 0 1 7 0v3M12 14.5v2',
    check: 'M5 12.500 10 17.500 19.500 7',
    mailbox: 'M8 6h8.500a4 4 0 0 1 4 4v7h-17v-6.500A4.500 4.500 0 0 1 8 6a4.500 4.500 0 0 1 4.500 4.500V17M6.500 11h3M16.500 6v4.500M12 17v4',
    bell: 'M12 4a5.500 5.500 0 0 0-5.500 5.500c0 5-2 6.500-2 7.500h15c0-1-2-2.500-2-7.500A5.500 5.500 0 0 0 12 4ZM10 20.500h4M12 2.500V4',
    people: 'M9 11.500a3.500 3.500 0 1 0 0-7 3.500 3.500 0 0 0 0 7ZM2.500 19.500c0-3.500 3-5.500 6.500-5.500s6.500 2 6.500 5.500M16 5a3.300 3.300 0 0 1 0 6.300M18 14.500c2.200.8 3.500 2.600 3.500 5',
    star: 'M12 3.5l2.7 5.5 6 .9-4.35 4.25 1.03 6L12 17.3l-5.38 2.85 1.03-6L3.3 9.9l6-.9Z',
  } as const;
  export type IconName = keyof typeof paths;
</script>

<script lang="ts">
  let { name, size = 26 }: { name: IconName; size?: number } = $props();
</script>

<svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true">
  <path
    d={paths[name]}
    stroke="currentColor"
    stroke-width="2.1"
    stroke-linecap="round"
    stroke-linejoin="round"
  />
</svg>
