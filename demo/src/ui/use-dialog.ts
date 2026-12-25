import { find, setText } from './dom'

/** The "Use it in your app" panel. `code` is asked for each time the panel opens. */
export function setUpUseDialog(code: () => string): void {
  const dialog = find('use', HTMLDialogElement)
  const sample = find('use-code', HTMLElement)
  const copied = find('use-copied', HTMLElement)

  const opener = find('open-use', HTMLButtonElement)
  opener.hidden = false
  opener.addEventListener('click', () => {
    setText(sample, code())
    setText(copied, '')
    dialog.showModal()
  })
  find('use-close', HTMLButtonElement).addEventListener('click', () => dialog.close())
  dialog.addEventListener('click', (event) => {
    // A click on the backdrop reports the dialog itself as its target.
    if (event.target === dialog && isOutside(dialog, event)) dialog.close()
  })
  find('use-copy', HTMLButtonElement).addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(sample.textContent)
      setText(copied, 'Code copied.')
    } catch {
      window.getSelection()?.selectAllChildren(sample)
      setText(
        copied,
        'The browser did not allow copying. The code is selected, so you can copy it yourself.',
      )
    }
  })
}

function isOutside(dialog: HTMLDialogElement, event: MouseEvent): boolean {
  const { left, right, top, bottom } = dialog.getBoundingClientRect()
  const { clientX: x, clientY: y } = event
  return x < left || x > right || y < top || y > bottom
}
