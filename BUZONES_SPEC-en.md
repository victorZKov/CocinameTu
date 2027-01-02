# BUZONES_SPEC.md — Shared mailboxes (Phase 9)

> English translation of [`BUZONES_SPEC.md`](./BUZONES_SPEC.md). If they differ, the Spanish version applies.

Status: **in development**. The rules in section 1 were approved by Victor on 2027-01-02.

It replaces the Phase 7 mailbox (`SHARING_SPEC.md`, channel D), which was an inbox: only the person who created it could read it, and the recipes disappeared once collected. It does not change sending a single recipe by link (channel A).

## 1. What a shared mailbox is

A shared mailbox is a common place for recipes for several people.

1. All members see the recipes in the shared mailbox and can upload their own.
2. A recipe in the shared mailbox can only be changed by the person who uploaded it. It can be removed by the person who uploaded it or by a person in charge.
3. If the person who uploaded it corrects it, it changes for everyone without uploading it again.
4. Any member can press «Guardar en mis recetas» (Save to my recipes). That creates a copy of their own, independent of the one in the shared mailbox.
5. The recipes in the shared mailbox can be viewed offline.
6. People join with an invitation link, and a person in charge accepts each one.
7. A member can leave and a person in charge can remove them. They stop seeing the recipes in the shared mailbox and keep the copies they saved.
8. Someone who does not have the app sees a page that takes them to install it; afterwards they tap the link again.
9. Recipes do not expire. The shared mailbox is deleted when the person who created it closes it or when the last member leaves.
10. In the recipe list, the recipes that are in a shared mailbox carry a mark with its name.
11. A person can create and belong to several shared mailboxes, for example one with each branch of the family. They are independent: the members of one do not see the recipes or the people of another, nor do they know that it exists. A recipe can be put in several.
12. The person who creates the shared mailbox is its first person in charge and can appoint others. All of them accept and remove people, invite, and remove recipes. Only the person who created it can close it; if that person is no longer there, any person in charge can. The last person in charge has to appoint another before leaving.
13. The recipes of someone who leaves stay in the shared mailbox. A person in charge can remove them.

## 2. Screens

### 2.1. Recipe list
- Your own recipes and those from the shared mailboxes appear together. Searching, cooking and making the book work the same with all of them.
- Mark: a label with an icon and the **name of the shared mailbox**. Each shared mailbox has a colour, but the name is always written out: colour alone is not enough for someone who cannot tell it apart, or for a screen reader.
- A recipe of your own that has not been uploaded carries no mark. A recipe of your own uploaded to a shared mailbox appears **once**, with the mark.
- A recipe in two shared mailboxes carries both marks.
- Filter above the list: «Todas» (All), «Solo mías» (Only mine) and one per shared mailbox. It does not appear if there are no shared mailboxes.

### 2.2. Recipe page
- Your own: button «Poner en un buzón» (Put in a shared mailbox), which asks which one if there is more than one.
- Another person's: «La puso Rosa en Familia Zaragoza» (Rosa put it in Familia Zaragoza) and the button «Guardar en mis recetas». There is no «Corregir» (Correct).
- Deleting a recipe of your own that is in a shared mailbox asks: «¿Quitarla también del buzón?» (Remove it from the shared mailbox too?).

### 2.3. Shared mailboxes
- It replaces «Recibir recetas de la familia» (Receive recipes from the family) in Settings. With at least one shared mailbox, it can also be reached from the list filter.
- Create: the app asks for the name of the shared mailbox and the name the others will see you by.
- Each shared mailbox: its recipes, its members, «Invitar» (Invite), and «Salir» (Leave) or «Cerrar el buzón» (Close the shared mailbox).
- Requests appear in Notices (2.5) and in the shared mailbox: «Rosa quiere entrar en Familia Zaragoza» (Rosa wants to join Familia Zaragoza), with «Aceptar» (Accept) and «No aceptar» (Do not accept).

### 2.4. Invitation
- The link opens the app: «¿Quieres entrar en el buzón Familia Zaragoza?» (Do you want to join the shared mailbox Familia Zaragoza?). The app asks for the name and then shows «Esperando a que te acepten» (Waiting to be accepted).
- There are no notifications with the app closed: the request and the reply are seen when it is opened. With the app open on Home, Notices or Mailboxes, it checks every 20 seconds.

### 2.5. Notices
- A button with a bell and the word «Avisos» (Notices) on «Inicio» (Home), with the number of unseen notices.
- Notices that ask for a reply: someone wants to join. They stay at the top until they are answered.
- Informational notices: you have been accepted or not, new recipes (grouped: «Rosa ha puesto 3 recetas en Familia Zaragoza» (Rosa has put 3 recipes in Familia Zaragoza)), someone has left, you have been removed or the shared mailbox has been closed. Tapping them opens the recipe or the shared mailbox.
- A corrected or removed recipe generates no notice.
- They are marked as seen when the screen is opened and are deleted after 30 days. They are stored only on the phone (`space_notices`), which creates them when it synchronises: the server does not know about them.
- Each shared mailbox allows muting the notices about new recipes.

## 3. Data on the phone (`crates/db`)

- `spaces`: id, server, identity, epoch keys, state of the log (`SpaceState`), colour, cursors, muted flag and situation (`waiting`, `active`, `rejected`, `left`, `removed`, `closed`).
- `space_recipes`: shared mailbox, id in the shared mailbox, local `recipe_id`, whether it is mine, current signed header and change pending to be sent. It is what feeds the mark and makes it possible to work offline.
- `space_notices`: notices.

Other people's recipes are stored in the normal recipe tables, so that search, cooking and the book do not have a second code path. They are read-only at the Rust boundary, not only on the screen. The notes and rating that each person adds are local and are not sent.

These tables are included in «Guardar copia completa» (Save full backup). Private keys have the same protection as the rest of the database.

### 3.1. Contract with the screens

Names of the TypeScript interface (`RecetarioBackend`), all optional because the web does not have them. The Tauri commands have the same names in `cmd_snake_case`.

- `listSpaces(): SpaceView[]` does not use the network. `syncSpaces(): { offline: boolean }` does, and afterwards the list, the recipes and the notices have to be requested again.
- `createSpace(name, myName): SpaceView`, `renameSpace(spaceId, name)`, `closeSpace(spaceId)`, `leaveSpace(spaceId)`, `forgetSpace(spaceId)` (removes from the list one you no longer belong to), `muteSpace(spaceId, muted)`.
- `previewSpaceInvite(text): { space_id, space_name, invited_by, status: SpaceStatus | null }`, `requestJoinSpace(text, myName): SpaceView`, `cancelJoinSpace(spaceId)`.
- `spaceInviteLink(spaceId): string` and `renewSpaceInvite(spaceId): string`.
- `admitToSpace(spaceId, memberId)`, `rejectFromSpace(spaceId, memberId)`, `setSpaceAdmin(spaceId, memberId, admin)`, `removeFromSpace(spaceId, memberId)`.
- `putRecipeInSpace(recipeId, spaceId)`, `retireRecipeFromSpace(recipeId, spaceId)`, `saveSpaceRecipeCopy(recipeId): string` (id of the copy).
- `listNotices(): SpaceNotice[]`, `markNoticesSeen()`.

```ts
type SpaceStatus = 'waiting' | 'active' | 'rejected' | 'left' | 'removed' | 'closed';
interface SpaceMemberView { member_id: string; name: string; admin: boolean; founder: boolean; me: boolean }
interface SpaceView {
  space_id: string; name: string; color: number; // 0 a 5
  status: SpaceStatus; my_name: string; admin: boolean; can_close: boolean; last_admin: boolean;
  members: SpaceMemberView[]; requests: { member_id: string; name: string }[];
  recipe_count: number; muted: boolean; unsent_changes: number;
}
interface RecipeSpaceMark { space_id: string; name: string; color: number; author_name: string; mine: boolean; can_retire: boolean }
// Las fichas y los elementos de la lista de recetas añaden: spaces: RecipeSpaceMark[]; read_only: boolean
interface SpaceNotice {
  id: string; space_id: string; space_name: string;
  kind: 'join_request' | 'admitted' | 'rejected' | 'new_recipes' | 'member_joined' | 'member_left' | 'became_admin' | 'removed' | 'closed';
  person: string | null; count: number; recipe_id: string | null; member_id: string | null; at: number; seen: boolean;
}
```

Membership changes need a connection and return an error if there is none. Putting, correcting and removing recipes works offline and is sent later.

## 4. Encryption (`crates/crypto/src/spaces.rs`)

The server cannot read recipes, shared mailbox names or people's names.

- **One identity per shared mailbox.** For each shared mailbox, each phone creates an X-Wing key pair, an `Ed25519 + ML-DSA-65` signing key pair and an access token. The member identifier is the fingerprint of the signing key. Someone who leaves and comes back uses a new identity.
- **Signed log.** Joins, removals, roles, name and invitation are numbered entries chained by hash, each one signed by whoever makes it. The server and the phones apply the log with the same code (`SpaceState::apply`), which checks signature, order and permission. The server cannot add or change entries.
- **Epoch key.** A 32-byte symmetric key with which the recipes and the names are encrypted (`XChaCha20-Poly1305`). When someone is accepted, they are given all of them, encrypted with their X-Wing key.
- **When someone is removed** a new epoch is opened and its key is distributed to those who remain. If they leave on their own, it is opened by the phone of the first person in charge that synchronises. What is uploaded afterwards cannot be read by the person who left. What came before was already on their phone: that cannot be undone, and the app does not promise otherwise.
- **Recipes.** Each version is signed over shared mailbox, recipe, version number, epoch, author and hash of the encrypted content. Retiring it is a header signed by the author or by a person in charge, and it is final.
- **Invitation.** `https://cocinametu.es/b/{id}#{secreto}`. What comes after `#` does not reach the server. The secret decrypts the name of the shared mailbox, who is inviting and the hash of the first entry, and encrypts the join request, which only the people in charge can read. The link does not give access to the recipes. Creating a new link voids the previous one.

## 5. Server (`crates/relay-server`)

New routes under `/v1/spaces/{id}`, separate from `/v1/mailbox`. The messages are in `crates/crypto/src/space_wire.rs`. «Miembro» (member) means the headers `x-space-member` and `x-space-token`; «invitación» (invitation), `x-space-invite`.

| Route | Who | What it does |
|---|---|---|
| `POST /v1/spaces` | anyone, with a limit per IP | Creates the shared mailbox with its first entry |
| `GET …/invite` | invitation | Encrypted `InviteInfo`. With a voided link or a non-existent shared mailbox it responds with the same `404 invite_not_found` |
| `PUT …/requests/{miembro}` | invitation | Asks to join. Repeating it with the same token replaces it |
| `GET …/requests/{miembro}` | token of the person asking | `waiting`, `admitted` or `rejected` |
| `GET …/requests` | person in charge | Unanswered requests |
| `DELETE …/requests/{miembro}` | person in charge, or the person asking | Do not accept, or withdraw the request |
| `POST …/events` | member who signs | Adds an entry. `409 space_conflict` if it is not the next one |
| `GET …/changes?events_after=&recipes_after=&limit=` | member | Entries and changed recipes. Someone who is no longer a member receives the entries up to their removal and no recipes |
| `PUT …/recipes/{receta}` | member who signs | Uploads a version or the retirement. `409` if it is not the next one |
| `GET …/recipes/{receta}/blob?version=` | member | Encrypted content. `404` if there is already another version |

- The identifier is random, 128 bits. The name is not part of it.
- The server stores only the hash of each token. When someone is removed, their token is only valid for reading the entries up to their removal.
- Only the latest version of each recipe's content is stored. Of the retired ones, the header remains.
- When a shared mailbox is closed, the contents are deleted immediately and the rest after 30 days.
- Initial limits: 50 members, 500 recipes and 500 MiB per shared mailbox; 20 pending requests, which expire after 30 days; 5,000 entries, of which the last 100 are reserved for removals, key changes and closing; 10,000 shared mailboxes; and a configurable global disk limit. Each one has its own error code.

## 6. Links that open the app

- Android: `assetlinks.json` on the website and an `intent-filter` with `autoVerify`. The signature is the same on Play and in the APK from the website.
- iPhone: `apple-app-site-association` and the "Associated Domains" permission, which has to be enabled on the app identifier and in the signing profile.
- They apply only to `/b/`. Single recipes (`/s/`) still open in the browser.
- The page also uses `cocinametu://b/{id}#{secreto}`, which opens the app without depending on the website verification.
- If the link opens in the browser, the page offers «Abrir CocinameTu» (Open CocinameTu) and the stores.

## 7. Connected computer

The connected computer shows your own recipes, including those that are in a shared mailbox. Other people's recipes are not sent to the computer: they are viewed on the phone, as is the management of the shared mailboxes.

## 8. Old mailboxes

No new ones are created. If someone has uncollected submissions, «Recetas por recoger» (Recipes to collect) appears in Settings until they collect them. `/v1/mailbox` and `/m/` keep serving version 1.0.3 until no old mailboxes remain, and are then deleted.

## 9. Legal texts and stores

- Privacy: the shared mailbox stores encrypted recipes until they are removed; who sees them; what happens on leaving.
- Stores: review the answers about content shared between users. Removing a member and removing a recipe cover content control; a way to notify support from the shared mailbox is missing.

## 10. Order of work

1. `crates/crypto`: epochs, signatures, invitation and request.
2. `crates/relay-server`: routes, limits and permission tests.
3. `crates/db` and Tauri boundary: tables, synchronisation and read-only.
4. Screens and list mark.
5. Links that open the app and the `/b/` page.
6. Connected computer, legal texts and removal of the old screen.

It is considered finished with a test between a real iPhone and a real Android: create, invite, accept, upload, correct, save a copy, remove a member and work offline.
