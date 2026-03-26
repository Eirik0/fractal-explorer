import { type FractalDescriptor, MSG_TYPE_SETTINGS, type WorkerMessage } from "./api"
import { assert } from "./assert"
import { createSelectRow, createSliderSettingRows } from "./ui.utilities"

const FRACTAL_MANDELBROT = "mandelbrot"
const LABEL_MANDELBROT = "Mandelbrot"
const FRACTAL_JULIA = "julia"
const LABEL_JULIA = "Julia"

type FractalType = typeof FRACTAL_MANDELBROT | typeof FRACTAL_JULIA

const FRACTAL_OPTIONS: [FractalType, string][] = [
  [FRACTAL_MANDELBROT, LABEL_MANDELBROT],
  [FRACTAL_JULIA, LABEL_JULIA],
]

const preventPropagation = (event: Event) => {
  event.stopPropagation()
}

class SettingsController {
  private fractalSettings_: HTMLDivElement

  private fractal_: FractalType = FRACTAL_MANDELBROT
  private maxIterations_ = 100_000
  private cx_ = -0.8
  private cy_ = 0.156

  constructor(private worker_: Worker) {
    const settingsButton = document.querySelector<HTMLButtonElement>("#settings-button")
    const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane")
    const fractalSelector = document.querySelector<HTMLDivElement>("#fractal-selector")
    const fractalSettings = document.querySelector<HTMLDivElement>("#fractal-settings")

    assert(
      settingsButton && settingsPane && fractalSelector && fractalSettings,
      "Required settings elements not found in the DOM",
    )

    this.fractalSettings_ = fractalSettings
    const selectRow = createSelectRow("Fractal:", FRACTAL_OPTIONS, FRACTAL_MANDELBROT, fractal => {
      this.fractal_ = fractal
      this.handleFractalChange_()
    })
    fractalSelector.append(selectRow)

    settingsButton.addEventListener("click", () => settingsPane.classList.toggle("hidden"))
    settingsButton.addEventListener("mousedown", preventPropagation)

    settingsPane.addEventListener("mousedown", preventPropagation)
    settingsPane.addEventListener("wheel", preventPropagation, { passive: false })

    this.handleFractalChange_()
  }

  private handleFractalChange_() {
    this.buildFractalSettings_()
    this.sendSettings_()
  }

  private buildFractalSettings_() {
    this.fractalSettings_.innerHTML = ""

    switch (this.fractal_) {
      case FRACTAL_MANDELBROT: {
        this.buildMandelbrotSettings_()
        break
      }
      case FRACTAL_JULIA: {
        this.buildJuliaSettings_()
        break
      }
    }
  }

  private buildMandelbrotSettings_() {
    this.fractalSettings_.append(...this.createMaxIterationsRows_())
  }

  private buildJuliaSettings_() {
    const cxRows = createSliderSettingRows("cx:", "-2", "2", "0.001", this.cx_, Number.parseFloat, parsed => {
      this.cx_ = parsed
      this.sendSettings_()
    })

    const cyRows = createSliderSettingRows("cy:", "-2", "2", "0.001", this.cy_, Number.parseFloat, parsed => {
      this.cy_ = parsed
      this.sendSettings_()
    })

    this.fractalSettings_.append(...cxRows, ...cyRows, ...this.createMaxIterationsRows_())
  }

  private createMaxIterationsRows_() {
    return createSliderSettingRows(
      "Max Iterations:",
      "1000",
      "1000000",
      "1000",
      this.maxIterations_,
      Number.parseInt,
      parsed => {
        this.maxIterations_ = parsed
        this.sendSettings_()
      },
    )
  }

  private sendSettings_() {
    let descriptor: FractalDescriptor

    switch (this.fractal_) {
      case FRACTAL_MANDELBROT: {
        descriptor = { fractal: FRACTAL_MANDELBROT }
        break
      }
      case FRACTAL_JULIA: {
        descriptor = { fractal: FRACTAL_JULIA, cx: this.cx_, cy: this.cy_ }
        break
      }
    }

    const settingsMessage: WorkerMessage = {
      type: MSG_TYPE_SETTINGS,
      maxIterations: this.maxIterations_,
      ...descriptor,
    }

    this.worker_.postMessage(settingsMessage)
  }
}

export function initializeSettingsController(worker: Worker) {
  new SettingsController(worker)
}
