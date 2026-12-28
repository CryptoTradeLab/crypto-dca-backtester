/**
 * Освобождает порт 5173 перед `npm run dev` (Tauri beforeDevCommand).
 * На Windows зависший Vite блокирует cargo tauri dev.
 */
import { execSync } from 'node:child_process'
import { platform } from 'node:os'

const PORT = 5173

function freePortWindows() {
  try {
    const out = execSync(`netstat -ano | findstr :${PORT}`, { encoding: 'utf8' })
    const pids = new Set()
    for (const line of out.split('\n')) {
      if (!line.includes('LISTENING')) continue
      const parts = line.trim().split(/\s+/)
      const pid = parts[parts.length - 1]
      if (pid && /^\d+$/.test(pid) && pid !== '0') pids.add(pid)
    }
    for (const pid of pids) {
      try {
        execSync(`taskkill /PID ${pid} /F`, { stdio: 'ignore' })
        console.log(`[free-port] остановлен процесс ${pid} на порту ${PORT}`)
      } catch {
        // процесс уже завершился
      }
    }
  } catch {
    // порт свободен
  }
}

function freePortUnix() {
  try {
    execSync(`lsof -ti :${PORT} | xargs -r kill -9`, { stdio: 'ignore', shell: true })
  } catch {
    // порт свободен
  }
}

if (platform() === 'win32') {
  freePortWindows()
} else {
  freePortUnix()
}
