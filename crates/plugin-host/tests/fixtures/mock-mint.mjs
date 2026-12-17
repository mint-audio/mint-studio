// Starts the OIDC spike's mock Mint server (fictional account), prints its URL, and expires access tokens on an "expire" line and answers "expired".
import readline from "node:readline";

const { startMock } = await import(process.env.MOCK_MINT_MODULE);
const mock = await startMock();
console.log(`MOCK Mint on ${mock.url}`);
readline.createInterface({ input: process.stdin }).on("line", (line) => {
  if (line === "expire") {
    mock.expireAll();
    console.log("expired");
  }
});
