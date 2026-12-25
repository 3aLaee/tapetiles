import type { Interval } from '../view/transform'

/** Code that loads the range on screen. The address is quoted as JSON, so it cannot break out. */
export function codeFor(manifest: string, view: Interval, width: number): string {
  const instant = (time: number): string => new Date(time).toISOString()
  return `import { open } from 'tapetiles'

const market = await open(${JSON.stringify(manifest)})

const view = await market.view({
  from: new Date('${instant(view.from)}'),
  to: new Date('${instant(view.to)}'),
  width: ${Math.round(width)}, // of your chart, in pixels
})

if (view.kind === 'bars') {
  // One bar per entry: view.time, view.open, view.high, view.low, view.close
} else {
  // One trade per entry: view.time, view.price, view.qty, view.side
}

console.log(market.stats) // requests and bytes so far
`
}
