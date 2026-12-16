import QtQuick

// A gravacao nao mora mais em RAM. Medido antes desta mudanca: 116 KB por
// amostra como objeto JS, quase tudo lista de processos, ou ~10 GB num span de
// 24 h DENTRO do processo do shell do Omarchy, onde estourar derruba a sessao
// grafica. O que fica em RAM agora e a serie reduzida (231 bytes medidos), e a
// amostra cheia vai para o disco pelo `record append`.
//
// O caso afirma as duas metades: a amostra cheia NAO entra no buffer, e a
// reduzida guarda tudo que a pagina desenha.
Harness {
  id: test

  property var failures: []

  function cheia(n) {
    return {
      timestamp: "12:00:0" + n,
      cpu: 10 + n, mem: 20 + n, io_mb: 1.5, gpu: 3,
      read_bps: 100, write_bps: 200, net_rx_bps: 300, net_tx_bps: 400,
      net_rate: 700, cpu_temp_c: 47.6, gpu_temp_c: 51.2, disk_temp_c: 33,
      fan_rpm: 1200, per_core_temp_c: [40, 41],
      processes: [
        { name: "claude", cmd: "/usr/bin/claude", cpu_percent: 24, mem_bytes: 412319744 },
        { name: "firefox", cmd: "/usr/bin/firefox", cpu_percent: 9, mem_bytes: 1024 }
      ]
    }
  }

  onReady: {
    var page = test.page
    var reduzida = page.reducedSample(test.cheia(1))

    // A parte cara nao pode sobreviver no que fica em RAM.
    if (reduzida.processes !== undefined) {
      test.failures.push("a amostra reduzida ainda carrega processes, que e justamente o peso")
    }

    // Tudo que a pagina le para desenhar tem que continuar la. A lista veio de
    // grep na propria pagina, nao de memoria.
    var exigidos = ["timestamp", "cpu", "mem", "io_mb", "gpu", "read_bps",
                    "write_bps", "net_rx_bps", "net_tx_bps", "net_rate",
                    "cpu_temp_c", "gpu_temp_c", "disk_temp_c", "fan_rpm",
                    "per_core_temp_c"]
    for (var i = 0; i < exigidos.length; i++) {
      if (reduzida[exigidos[i]] === undefined) {
        test.failures.push("a amostra reduzida perdeu o campo " + exigidos[i]
                           + ", que a pagina desenha")
      }
    }
    if (reduzida.cpu_temp_c !== 47.6) {
      test.failures.push("cpu_temp_c chegou como " + reduzida.cpu_temp_c + ", esperado 47.6")
    }
    if (reduzida.per_core_temp_c.length !== 2) {
      test.failures.push("per_core_temp_c perdeu os nucleos")
    }

    // O nome do processo de topo e o que o scrub mostra enquanto a janela do
    // disco nao chegou, entao ele atravessa a reducao.
    if (reduzida.top_process !== "claude") {
      test.failures.push("top_process veio '" + reduzida.top_process + "', esperado 'claude'")
    }

    // Amostra sem processos nao pode virar undefined no lugar de "".
    var semProc = page.reducedSample({ timestamp: "t", cpu: 1 })
    if (semProc.top_process !== "") {
      test.failures.push("sem processos, top_process deveria ser string vazia, veio "
                         + JSON.stringify(semProc.top_process))
    }

    test.verdict("spool-keeps-ram-flat", test.failures)
  }
}
