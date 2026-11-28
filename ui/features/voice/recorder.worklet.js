// recorder.worklet.js — AudioWorklet for voice.js: forwards each mono input block
// (Float32, at the AudioContext's 16 kHz rate) to the main thread.
class LemonRecorder extends AudioWorkletProcessor {
  process(inputs) {
    const ch = inputs[0]?.[0];
    if (ch?.length) this.port.postMessage(ch.slice(0));
    return true;
  }
}
registerProcessor("lemon-recorder", LemonRecorder);
