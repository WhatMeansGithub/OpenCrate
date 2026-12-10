<script lang="ts">
  // Draws the question from `dialog.svelte.ts`. A native <dialog> opened with
  // `showModal` sits above every other layer, including other dialogs.
  import { questions } from "$lib/dialog.svelte";

  const question = $derived(questions[0]);
  const destructive = $derived(/^(delete|remove|quit)/i.test(question?.okLabel ?? ""));

  /** Open as soon as the element exists, with the safe button focused. */
  function modal(node: HTMLDialogElement) {
    node.showModal();
    node.querySelector<HTMLButtonElement>("[data-cancel]")?.focus();
  }
</script>

{#if question}
  {#key question}
    <dialog
      use:modal
      aria-label={question.title ?? "Confirm"}
      oncancel={(e) => {
        e.preventDefault();
        question.answer(false);
      }}
    >
      {#if question.title}<h2>{question.title}</h2>{/if}
      <p>{question.message}</p>
      <div class="buttons">
        <button class="secondary" data-cancel onclick={() => question.answer(false)}>
          {question.cancelLabel ?? (question.okLabel ? "Cancel" : "No")}
        </button>
        <button class={destructive ? "danger" : "primary"} onclick={() => question.answer(true)}>
          {question.okLabel ?? "Yes"}
        </button>
      </div>
    </dialog>
  {/key}
{/if}

<style>
  dialog {
    width: min(460px, calc(100vw - 32px));
    max-height: calc(100vh - 64px);
    overflow-y: auto;
    padding: 16px 20px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--panel);
    color: var(--text);
    box-shadow: 0 12px 40px rgba(0, 0, 0, 0.45);
  }
  dialog::backdrop {
    background: rgba(0, 0, 0, 0.5);
  }
  h2 {
    margin: 0 0 8px;
    font-size: 15px;
  }
  p {
    margin: 0 0 16px;
    white-space: pre-line;
    overflow-wrap: anywhere;
    line-height: 1.45;
  }
  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
