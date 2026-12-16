import QtQuick

// O span custom aceita ate 1440 minutos (24 h), nao 120. O caso existe porque
// o limite real nao estava afirmado em lugar nenhum, e uma recusa silenciosa e
// indistinguivel de um teto baixo para quem esta usando.
Harness {
  id: test

  property var failures: []

  onReady: {
    var page = test.page

    // O maior span que a pagina oferece tem que entrar.
    page.applyCustomMinutes("1440")
    if (page.customSpanSeconds !== 1440 * 60) {
      test.failures.push("1440 min deveria valer 86400 s, veio " + page.customSpanSeconds)
    }
    if (page.zoomLabel !== "CUSTOM") {
      test.failures.push("aplicar o span custom deveria trocar o zoomLabel para CUSTOM, veio "
                         + page.zoomLabel)
    }
    // A caixa fecha ao aplicar, senao o usuario nao sabe se pegou.
    if (page.customInputOpen) {
      test.failures.push("a caixa continuou aberta depois de aplicar")
    }

    // Um minuto e o piso.
    page.applyCustomMinutes("1")
    if (page.customSpanSeconds !== 60) {
      test.failures.push("1 min deveria valer 60 s, veio " + page.customSpanSeconds)
    }

    // Acima do teto nao pode passar calado: tem que recusar E dizer.
    var antes = page.customSpanSeconds
    page.applyCustomMinutes("1441")
    if (page.customSpanSeconds !== antes) {
      test.failures.push("1441 min passou do teto de 1440")
    }
    if (String(page.sessionNotification).length === 0) {
      test.failures.push("recusa silenciosa: nada foi dito ao usuario")
    }

    // Texto que nao e numero inteiro tambem e recusado com aviso.
    page.sessionNotification = ""
    antes = page.customSpanSeconds
    page.applyCustomMinutes("12abc")
    if (page.customSpanSeconds !== antes) {
      test.failures.push("'12abc' foi aceito como span")
    }
    if (String(page.sessionNotification).length === 0) {
      test.failures.push("'12abc' recusado sem avisar o usuario")
    }

    page.applyCustomMinutes("0")
    if (page.customSpanSeconds === 0) {
      test.failures.push("0 min foi aceito e zeraria o span")
    }

    test.verdict("custom-span-limits", test.failures)
  }
}
