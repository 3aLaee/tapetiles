import { find, setText } from './dom'

export interface Message {
  readonly text: string
  /** `centre` for messages that replace the chart, `aside` for ones that sit below it. */
  readonly place: 'centre' | 'aside'
  readonly action?: { readonly label: string; readonly run: () => void }
}

/** The one place on the page that reports loading, problems and empty ranges. */
export class Notice {
  readonly #box = find('notice', HTMLElement)
  readonly #text = find('notice-text', HTMLElement)
  readonly #button = find('notice-action', HTMLButtonElement)
  #run: (() => void) | undefined

  constructor() {
    this.#button.addEventListener('click', () => this.#run?.())
  }

  show(message: Message | null): void {
    this.#box.hidden = message === null
    this.#run = message?.action?.run
    if (!message) return
    setText(this.#text, message.text)
    this.#box.classList.toggle('aside', message.place === 'aside')
    this.#button.hidden = !message.action
    if (message.action) setText(this.#button, message.action.label)
  }
}
