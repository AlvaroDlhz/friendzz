<script lang="ts">
  // Las ventanas de la cuenta, que se pueden abrir desde cualquier sitio.
  import { account } from '../lib/account.svelte';
  import AddDeviceDialog from './AddDeviceDialog.svelte';
  import PhraseDialog from './PhraseDialog.svelte';
  import RemoveDeviceDialog from './RemoveDeviceDialog.svelte';

  const close = () => (account.dialog = null);
</script>

{#if account.dialog?.kind === 'phrase'}
  <PhraseDialog onclose={close} />
{:else if account.dialog?.kind === 'add'}
  <AddDeviceDialog onclose={close} />
{:else if account.dialog?.kind === 'remove'}
  <RemoveDeviceDialog id={account.dialog.device} onclose={close} />
{/if}
