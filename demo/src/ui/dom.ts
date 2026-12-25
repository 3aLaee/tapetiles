/** Finds an element the page is built with. A missing one is a mistake in index.html. */
export function find<T extends Element>(id: string, type: new () => T): T {
  const element = document.getElementById(id)
  if (!(element instanceof type)) throw new Error(`The page has no ${type.name} with id "${id}".`)
  return element
}

/** Writes only real changes, so text can be set every frame without costing layout. */
export function setText(element: Element, text: string): void {
  if (element.textContent !== text) element.textContent = text
}
