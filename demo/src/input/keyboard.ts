export interface KeyActions {
  /** Moves by a share of the view. */
  slide(share: number): void
  zoom(factor: number): void
  toStart(): void
  toEnd(): void
  showAll(): void
  /** Moves the reading to the next or previous bar or trade. */
  step(direction: 1 | -1): void
  toggleFootprint(): void
  dismiss(): void
}

const NUDGE = 0.12
const PAGE = 0.85
const KEY_ZOOM = 0.62

/**
 * The action for a key, or null. Keys that type a character only count while the chart has
 * focus, so they cannot surprise people who use speech input.
 */
export function actionFor(
  key: string,
  shift: boolean,
  chartFocused: boolean,
): ((actions: KeyActions) => void) | null {
  const reach = shift ? PAGE : NUDGE
  switch (key) {
    case 'ArrowLeft':
      return (actions) => actions.slide(-reach)
    case 'ArrowRight':
      return (actions) => actions.slide(reach)
    case 'ArrowUp':
      return (actions) => actions.zoom(KEY_ZOOM)
    case 'ArrowDown':
      return (actions) => actions.zoom(1 / KEY_ZOOM)
    case 'PageUp':
      return (actions) => actions.slide(-PAGE)
    case 'PageDown':
      return (actions) => actions.slide(PAGE)
    case 'Home':
      return (actions) => actions.toStart()
    case 'End':
      return (actions) => actions.toEnd()
    case 'Escape':
      return (actions) => actions.dismiss()
  }
  if (!chartFocused) return null
  switch (key) {
    case '+':
    case '=':
      return (actions) => actions.zoom(KEY_ZOOM)
    case '-':
    case '_':
      return (actions) => actions.zoom(1 / KEY_ZOOM)
    case '0':
      return (actions) => actions.showAll()
    case ',':
      return (actions) => actions.step(-1)
    case '.':
      return (actions) => actions.step(1)
    case 'v':
      return (actions) => actions.toggleFootprint()
    default:
      return null
  }
}

/** Listens on the whole window, but leaves keys alone while a control or dialog has focus. */
export function listenToKeys(canvas: HTMLCanvasElement, actions: KeyActions): void {
  window.addEventListener('keydown', (event) => {
    if (event.ctrlKey || event.metaKey || event.altKey) return
    const focused = document.activeElement
    if (focused !== canvas && focused !== document.body && focused !== null) return
    const action = actionFor(event.key, event.shiftKey, focused === canvas)
    if (!action) return
    event.preventDefault()
    action(actions)
  })
}
