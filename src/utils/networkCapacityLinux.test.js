// @vitest-environment node
import { expect, test } from 'vitest'
import { spawnSync } from 'node:child_process'

// Remote scripts require GNU/Linux even when the desktop runs elsewhere.
// The standard Linux npm test job runs the real flock/timeout integration suite.
test.skipIf(process.platform !== 'linux')('network capacity workers isolate failures and retain inherited locks', () => {
  const result = spawnSync('python3', ['scripts/test-network-capacity.py'], { encoding: 'utf8', timeout: 60_000 })
  expect(result.error).toBeUndefined()
  expect(result.status, result.stdout + result.stderr).toBe(0)
}, 65_000)
