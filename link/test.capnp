# To try the relay on this computer: workerd serve link/test.capnp
using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [(name = "main", worker = .relay)],
  sockets = [(name = "http", address = "*:8797", http = (), service = "main")]
);
const relay :Workerd.Worker = (
  modules = [
    (name = "worker.js", esModule = embed "worker.js"),
    (name = "page.html", text = embed "page.html"),
    (name = "pull.txt", text = embed "pull.txt"),
    (name = "sw.txt", text = embed "sw.txt")
  ],
  compatibilityDate = "2025-09-01",
  durableObjectNamespaces = [(className = "Room", uniqueKey = "fetchlink-test", enableSql = true)],
  durableObjectStorage = (inMemory = void),
  bindings = [(name = "ROOMS", durableObjectNamespace = "Room")]
);
