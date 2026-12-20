// Test worker (Task 45f): counts, and tells every page connected to it.
let n = 0;
const ports = [];
onconnect = (e) => {
  ports.push(e.ports[0]);
  e.ports[0].start();
};
setInterval(() => {
  n++;
  for (const p of ports) p.postMessage(n);
}, 500);
