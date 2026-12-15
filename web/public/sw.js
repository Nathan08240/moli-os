// Minimal service worker: lets the browser offer to install Moli. It caches
// nothing (the house is live data), every request goes to the network.
self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()));
self.addEventListener('fetch', () => {});
