import { expect, test } from 'claude-code/testing'

const PROPS = {
  title: 'Fanta canvas',
  isFocused: false,
  bodyColumns: 40,
  placement: 'dock',
  scroll: { offset: 0, bodyRows: 20 },
  view: {},
} as const

for (const surface of ['terminal', 'desktop'] as const) {
  test(`the ${surface} pane waits for a frame before drawing one`, async ($, on) => {
    on('ui.open', () => ({ value: { isPlaced: true } }))
    on('command.register', () => ({ value: undefined }))
    on('session.start', () => ({ cwd: '/tmp' }))
    await $.session.start({ cwd: '/tmp', surface, isInteractive: true })
    const ui = await $.ui.mount({
      plugin: 'fanta-canvas',
      surface,
      component: 'Pane',
      requestId: 'fanta-canvas',
      props: PROPS,
    })
    const waiting = await ui.find({ type: 'Text', text: /start|Waiting/ })
    expect(waiting == null).toBe(false)
    await ui.unmount()
  })
}

test('the vector view is read from the web export, never the project', async ($, on) => {
  const runs: string[][] = []
  const reads: string[] = []
  on('ui.open', () => ({ value: { isPlaced: true } }))
  on('command.register', () => ({ value: undefined }))
  on('session.start', () => ({ cwd: '/work' }))
  on('session.root', () => ({ value: '/work' }))
  on('fs.exists', (_, e) => ({ value: e.path === '/work/fanta.json' }))
  on('process.run', (_, e) => {
    runs.push([...e.argv])
    return {
      value: {
        exitCode: e.argv[0] === 'printenv' ? 1 : 0,
        stdout: '',
        stderr: '',
        isStdoutTruncated: false,
        isStderrTruncated: false,
      },
    }
  })
  on('process.spawn', async function* () {
    const page = { index: 0, name: 'Home' }
    const frame = { event: 'frame', out: '/work/previews/claude-pane.png', generation: 1, width: 10, height: 10, page }
    yield { stream: 'stdout' as const, text: `${JSON.stringify(frame)}\n` }
    return { value: { code: 0, signal: null } }
  })
  on('fs.read', (_, e) => {
    reads.push(e.path)
    const pages = 'const FANTA_PAGES = [{ "slug": "home", "name": "Home" }];\n'
    return { value: e.path.endsWith('pages.js') ? pages : '<svg xmlns="http://www.w3.org/2000/svg"/>' }
  })
  // The watch runs on after the command answers; it ends when fanta-mcp does.
  const exited = new Promise<void>(resolve => {
    on('state.set', async (_, e, next) => {
      const result = await next(e)
      if (JSON.stringify(e).includes('fanta-mcp exited.')) resolve()
      return result
    })
  })
  await $.session.start({ cwd: '/work', surface: 'desktop', isInteractive: true })
  await $.command.run({ command: 'fanta-canvas', args: '' })
  await exited
  expect(runs).toContainEqual(['fanta-site', '--plain', '/work', '/work/exports/claude-pane'])
  expect(reads).toEqual([
    '/work/exports/claude-pane/pages.js',
    '/work/exports/claude-pane/pages/home/page.svg',
  ])
})

test('the command explains itself when no project is found', async ($, on) => {
  on('ui.open', () => ({ value: { isPlaced: true } }))
  on('command.register', () => ({ value: undefined }))
  on('session.start', () => ({ cwd: '/tmp' }))
  on('session.root', () => ({ value: '/tmp' }))
  on('fs.exists', () => ({ value: false }))
  on('fs.list', () => ({ value: [] }))
  await $.session.start({ cwd: '/tmp', surface: 'terminal', isInteractive: true })
  const ran = await $.command.run({ command: 'fanta-canvas', args: '' })
  expect(String(ran?.text ?? '')).toContain('No Fanta project found')
})
