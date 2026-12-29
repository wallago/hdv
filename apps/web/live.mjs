import { execFileSync } from "node:child_process";
import { isIPv4 } from "node:net";
import { networkInterfaces } from "node:os";
import { createServer } from "vite";

function lanAddress() {
  const candidates = Object.entries(networkInterfaces())
    .filter(([name]) => !/^(docker|br-|veth|virbr|tun|wg|tailscale)/.test(name))
    .sort(([a], [b]) => Number(b.startsWith("wl")) - Number(a.startsWith("wl")));
  for (const [, addresses] of candidates) {
    const match = addresses?.find(
      ({ family, internal, address }) =>
        family === "IPv4" && !internal && /^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.)/.test(address),
    );
    if (match) return match.address;
  }
}

const host = process.argv[2] || lanAddress();
if (!host || !isIPv4(host) || host === "0.0.0.0") {
  console.error("Specify your computer's LAN IPv4 address, e.g. just live 192.168.1.42");
  process.exit(1);
}

const server = await createServer({ clearScreen: false, server: { host, port: 5173 } });
try {
  await server.listen();
  const address = server.httpServer.address();
  const url = `http://${host}:${address.port}/`;
  console.log(`Open ${url} on the same trusted network. Press Ctrl+C to stop.`);
  execFileSync("qrencode", ["-t", "UTF8", url], { stdio: "inherit" });
} catch (error) {
  await server.close();
  throw error;
}
