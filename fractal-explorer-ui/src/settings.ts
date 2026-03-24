import type { FractalDescriptor } from "./api"
import type { WorkerMessage } from "./client.worker"

const preventPropagation = (event: Event) => {
  event.stopPropagation()
}

function createRow(): HTMLDivElement {
  const row = document.createElement("div")
  row.classList.add("setting-row")
  return row
}

function createLabel(text: string): HTMLLabelElement {
  const label = document.createElement("label")
  label.classList.add("ui-element")
  label.textContent = text
  return label
}

function createInput(type: "number" | "range", min: string, max: string, step: string, value: string): HTMLInputElement {
  const input = document.createElement("input")
  input.classList.add("ui-interactive")
  input.type = type
  input.min = min
  input.max = max
  input.step = step
  input.value = value
  input.style.width = type === "number" ? "100px" : "100%"
  return input
}

function createLinkedInputs(
  min: string,
  max: string,
  step: string,
  value: string,
  onChange: (value: string) => void,
): { valueInput_: HTMLInputElement; slider_: HTMLInputElement } {
  const valueInput = createInput("number", min, max, step, value)
  const slider = createInput("range", min, max, step, value)

  slider.addEventListener("input", () => {
    valueInput.value = slider.value
    onChange(slider.value)
  })

  valueInput.addEventListener("input", () => {
    slider.value = valueInput.value
    onChange(valueInput.value)
  })

  return { valueInput_: valueInput, slider_: slider }
}

function createSliderSettingRows(
  labelText: string,
  min: string,
  max: string,
  step: string,
  value: string,
  onChange: (value: string) => void,
): HTMLDivElement[] {
  const row1 = createRow()
  const label = createLabel(labelText)
  const { valueInput_: valueInput, slider_: slider } = createLinkedInputs(min, max, step, value, onChange)
  row1.append(label, valueInput)

  const row2 = createRow()
  row2.append(slider)

  return [row1, row2]
}

export class SettingsController {
  private settingsButton_: HTMLButtonElement
  private settingsPane_: HTMLDivElement
  private fractalSelect_: HTMLSelectElement
  private fractalSettings_: HTMLDivElement

  // TODO think about this more
  private maxIterations_ = 100_000
  private cx_ = -0.8
  private cy_ = 0.156

  constructor(private worker_: Worker) {
    const settingsButton = document.querySelector<HTMLButtonElement>("#settings-button")
    const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane")
    const fractalSelect = document.querySelector<HTMLSelectElement>("#fractal-select")
    const fractalSettings = document.querySelector<HTMLDivElement>("#fractal-settings")

    if (!settingsButton || !settingsPane || !fractalSelect || !fractalSettings) {
      throw new Error("Required settings elements not found in the DOM")
    }

    this.settingsButton_ = settingsButton
    this.settingsPane_ = settingsPane
    this.fractalSelect_ = fractalSelect
    this.fractalSettings_ = fractalSettings

    this.initialize_()
  }

  private initialize_() {
    this.settingsButton_.addEventListener("click", () => this.settingsPane_.classList.toggle("hidden"))
    this.settingsButton_.addEventListener("mousedown", preventPropagation)

    this.settingsPane_.addEventListener("mousedown", preventPropagation)
    this.settingsPane_.addEventListener("wheel", preventPropagation, { passive: false })

    this.fractalSelect_.addEventListener("change", this.handleFractalChange_)

    this.handleFractalChange_()
  }

  private handleFractalChange_ = () => {
    this.buildSettingsUi_()
    this.sendSettings_()
  }

  private buildSettingsUi_() {
    this.fractalSettings_.innerHTML = ""
    const fractal = this.fractalSelect_.value

    switch (fractal) {
      case "mandelbrot": {
        this.buildMandelbrotSettings_()
        break
      }
      case "julia": {
        this.buildJuliaSettings_()
        break
      }
    }
  }

  private buildMandelbrotSettings_() {
    this.fractalSettings_.append(...this.createMaxIterationsRows_())
  }

  private buildJuliaSettings_() {
    const cxRows = createSliderSettingRows("cx:", "-2", "2", "0.001", this.cx_.toString(), value => {
      this.cx_ = Number.parseFloat(value)
      this.sendSettings_()
    })

    const cyRows = createSliderSettingRows("cy:", "-2", "2", "0.001", this.cy_.toString(), value => {
      this.cy_ = Number.parseFloat(value)
      this.sendSettings_()
    })

    this.fractalSettings_.append(...cxRows, ...cyRows, ...this.createMaxIterationsRows_())
  }

  private createMaxIterationsRows_() {
    return createSliderSettingRows("Max Iterations:", "1000", "1000000", "1000", this.maxIterations_.toString(), value => {
      const parsed = Number.parseInt(value, 10)
      if (!Number.isNaN(parsed)) {
        this.maxIterations_ = parsed
        this.sendSettings_()
      }
    })
  }

  private sendSettings_ = () => {
    const fractal = this.fractalSelect_.value
    let descriptor: FractalDescriptor

    switch (fractal) {
      case "mandelbrot": {
        descriptor = { fractal: "mandelbrot" }
        break
      }
      case "julia": {
        descriptor = { fractal: "julia", cx: this.cx_, cy: this.cy_ }
        break
      }
      default: {
        throw new Error(`Unknown fractal: ${fractal}`)
      }
    }

    const settingsMessage: WorkerMessage = {
      type: "settings",
      maxIterations: this.maxIterations_,
      ...descriptor,
    }

    this.worker_.postMessage(settingsMessage)
  }
}
