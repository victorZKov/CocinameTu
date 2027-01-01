/** Titular del servicio. Lo usan el aviso legal y la página de privacidad. */
export const COMPANY = {
  name: 'Kovimatic Limited',
  address: '5 Shackleton Grove, Lucan, Co. Dublin, Irlanda',
  vat: 'IE3713569OH',
  register: 'CRO 679900 (Companies Registration Office, Irlanda)',
  email: 'soporte@kovimatic.ie',
} as const;

/** Días que se guarda una receta enviada. Un test de `crates/relay-server` exige que coincida con el servidor. */
export const SHARE_DAYS = 90;
