import { abortable } from './async.js'

const MAX_REQUESTS = 4
/** Leaves room for a new view to start at once while a prefetch is running. */
const MAX_BACKGROUND_REQUESTS = 2

/** One place in the queue. */
export interface Ticket {
  /** Background work waits until nothing more urgent is waiting. */
  background: boolean
}

interface Waiting {
  ticket: Ticket
  start: () => void
}

/** Limits how many requests run at once, and lets the current view go first. */
export class RequestQueue {
  private waiting: Waiting[] = []
  private readonly running = new Set<Ticket>()

  async run<T>(ticket: Ticket, signal: AbortSignal, task: () => Promise<T>): Promise<T> {
    const turn = new Promise<void>((start) => this.waiting.push({ ticket, start }))
    this.startNext()
    try {
      await abortable(turn, signal)
      return await task()
    } finally {
      this.waiting = this.waiting.filter((entry) => entry.ticket !== ticket)
      this.running.delete(ticket)
      this.startNext()
    }
  }

  /** Makes a prefetch urgent because a view now waits for it. */
  promote(ticket: Ticket): void {
    ticket.background = false
    this.startNext()
  }

  private startNext(): void {
    while (this.running.size < MAX_REQUESTS) {
      const urgent = this.waiting.findIndex(({ ticket }) => !ticket.background)
      if (urgent < 0 && this.backgroundCount() >= MAX_BACKGROUND_REQUESTS) return
      const [next] = this.waiting.splice(Math.max(urgent, 0), 1)
      if (!next) return
      this.running.add(next.ticket)
      next.start()
    }
  }

  private backgroundCount(): number {
    return [...this.running].filter(({ background }) => background).length
  }
}
