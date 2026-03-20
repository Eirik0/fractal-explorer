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
): { valueInput: HTMLInputElement; slider: HTMLInputElement } {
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

  return { valueInput, slider }
}

export class SettingsController {
  private settingsButton: HTMLButtonElement
  private settingsPane: HTMLDivElement
  private fractalSelect: HTMLSelectElement
  private fractalSettings: HTMLDivElement

  constructor(private worker: Worker) {
    const settingsButton = document.querySelector<HTMLButtonElement>("#settings-button")
    const settingsPane = document.querySelector<HTMLDivElement>("#settings-pane")
    const fractalSelect = document.querySelector<HTMLSelectElement>("#fractal-select")
    const fractalSettings = document.querySelector<HTMLDivElement>("#fractal-settings")

    if (!settingsButton || !settingsPane || !fractalSelect || !fractalSettings) {
      throw new Error("Required settings elements not found in the DOM")
    }

    this.settingsButton = settingsButton
    this.settingsPane = settingsPane
    this.fractalSelect = fractalSelect
    this.fractalSettings = fractalSettings
  }

  public initialize() {
    this.settingsButton.addEventListener("click", this.handleToggleSettings)
    this.settingsButton.addEventListener("mousedown", preventPropagation)

    this.settingsPane.addEventListener("mousedown", preventPropagation)
    this.settingsPane.addEventListener("wheel", preventPropagation, { passive: false })

    this.fractalSelect.addEventListener("change", this.buildSettings)

    this.buildSettings()
  }

  private handleToggleSettings = () => {
    this.settingsPane.classList.toggle("hidden")
  }

  private buildSettings = () => {
    this.fractalSettings.innerHTML = ""
    const fractalType = this.fractalSelect.value

    if (fractalType === "mandelbrot") {
      this.buildMandelbrotSettings()
    }
  }

  private buildMandelbrotSettings() {
    const row1 = createRow()
    const label = createLabel("Max Iterations:")
    const { valueInput, slider } = createLinkedInputs("1000", "1000000", "1000", "100000", this.updateMaxIterations)
    row1.append(label, valueInput)

    const row2 = createRow()
    row2.append(slider)

    this.fractalSettings.append(row1, row2)
  }

  private updateMaxIterations = (value: string) => {
    const maxIterations = Number.parseInt(value, 10)
    if (!Number.isNaN(maxIterations)) {
      const settingsMessage: WorkerMessage = { type: "settings", maxIterations }
      this.worker.postMessage(settingsMessage)
    }
  }
}
