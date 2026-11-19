<script lang="ts">
  // A text box with a list of suggestions under it, drawn inside the page
  // (the browser's own <datalist> list can't be sized or styled). Typing
  // filters the list: values that start with the text come first, then the
  // ones that contain it. Arrow keys move, Enter or a click picks, Esc closes.
  interface Props {
    value: string;
    options: string[];
    placeholder?: string;
    label?: string;
  }
  let { value = $bindable(), options, placeholder = "", label = "Value" }: Props = $props();

  let open = $state(false);
  let active = $state(-1);
  let list: HTMLElement | undefined = $state();

  const MAX_SHOWN = 300;
  const shown = $derived.by(() => {
    const q = value.trim().toLowerCase();
    if (!q) return options.slice(0, MAX_SHOWN);
    const starts: string[] = [];
    const contains: string[] = [];
    for (const o of options) {
      const l = o.toLowerCase();
      if (l === q) continue; // already typed in full
      if (l.startsWith(q)) starts.push(o);
      else if (l.includes(q)) contains.push(o);
    }
    return [...starts, ...contains].slice(0, MAX_SHOWN);
  });

  function pick(v: string) {
    value = v;
    open = false;
    active = -1;
  }

  function scrollToActive() {
    list?.children[active]?.scrollIntoView({ block: "nearest" });
  }

  function key(e: KeyboardEvent) {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      if (!shown.length) return;
      e.preventDefault();
      open = true;
      const step = e.key === "ArrowDown" ? 1 : -1;
      active = (active + step + shown.length) % shown.length;
      scrollToActive();
    } else if (e.key === "Enter" && open && active >= 0 && shown[active] !== undefined) {
      e.preventDefault();
      e.stopPropagation();
      pick(shown[active]);
    } else if (e.key === "Escape" && open) {
      // Closes the list only, not the dialog around it.
      e.preventDefault();
      e.stopPropagation();
      open = false;
    }
  }
</script>

<div class="suggest">
  <input
    aria-label={label}
    type="text"
    autocomplete="off"
    {placeholder}
    bind:value
    onfocus={() => (open = true)}
    onblur={() => ((open = false), (active = -1))}
    oninput={() => ((open = true), (active = -1))}
    onkeydown={key}
  />
  {#if open && shown.length}
    <!-- mousedown (not click) so the pick happens before the input loses focus -->
    <ul bind:this={list} role="listbox">
      {#each shown as o, i (o)}
        <li role="option" aria-selected={i === active} class:active={i === active} onmousedown={(e) => (e.preventDefault(), pick(o))}>{o}</li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .suggest {
    position: relative;
    flex: 1;
    display: flex;
    min-width: 0;
  }
  input {
    flex: 1;
    min-width: 0;
    padding: 5px 8px;
    border: 1px solid var(--border);
    border-radius: 3px;
    background: var(--bg);
    color: var(--text);
    font: inherit;
    font-size: 13px;
  }
  input:focus {
    outline: none;
    border-color: var(--accent);
  }
  ul {
    position: absolute;
    top: 100%;
    left: 0;
    right: 0;
    z-index: 5;
    margin: 2px 0 0;
    padding: 2px;
    max-height: 260px;
    overflow-y: auto;
    list-style: none;
    border: 1px solid var(--border);
    border-radius: 3px;
    background: var(--panel);
    box-shadow: 0 6px 18px rgba(0, 0, 0, 0.35);
  }
  li {
    padding: 4px 8px;
    border-radius: 2px;
    font-size: 13px;
    cursor: pointer;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  li:hover,
  li.active {
    background: var(--hover, rgba(127, 127, 127, 0.2));
  }
</style>
