# Dimmer Switch — Panoramica e Caratteristiche

**Dimmer Switch** (v1.0.0) è un'utility per macOS progettata per modificare l'aspetto visivo di **singole finestre** (o dell'intero schermo) in tempo reale, superando i limiti nativi del sistema operativo.

---

## 1. Funzionalità Principali

* **Controllo per singola finestra:** Permette di alterare luminosità, temperatura colore e filtri visivi su una specifica finestra lasciando intatto il resto dello schermo.
* **Oscuramento estremo (Ultra-Dimming):** Riduce la luminosità di una finestra al di sotto del livello minimo consentito dallo schermo del Mac, ideale per l'uso al buio.
* **Schiarimento intelligente e Boost HDR:**
  * **Schiarimento delle ombre:** Solleva i dettagli nelle scene troppo scure (es. video o film guardati all'aperto sotto la luce del sole) riportandoli nella gamma visibile.
  * **Extra-luminosità su display HDR:** Sui Mac dotati di schermo HDR, sfrutta la riserva di luminosità extra solitamente riservata ai contenuti HDR per rendere più luminosa una singola finestra.
* **Temperatura colore e lettura notturna:** Rende le pagine bianche più calde per affaticare meno la vista durante la notte.
* **Modalità E-reader:** Trasforma una pagina web o un documento bianco abbagliante in una superficie simile all'inchiostro su carta, isolando solo quella specifica finestra.
* **Suggerimenti contestuali automatici:** L'app è in grado di rilevare il contenuto della finestra (ad esempio riconoscendo che un video in riproduzione è troppo scuro) e proporre una correzione rapida con un clic (*"Press Fix"*).

---

## 2. Filtri Visivi e Stili AI ("Looks")

Oltre alle regolazioni di luce e colore, Dimmer Switch offre effetti grafici applicati in tempo reale:

* **Stili predefiniti:** Effetti creativi e retrò come *CRT TV*, *Comic* (fumetto), *1-bit* e stili pittorici (es. *L'urlo* di Munch).
* **Creazione di stili personalizzati (Style Transfer):** È possibile trascinare qualsiasi dipinto, stampa o immagine all'interno dell'app; Dimmer Switch ne apprende lo stile artistico e lo applica in tempo reale per ridisegnare il contenuto della finestra.

---

## 3. Interfaccia e Controlli Rapidi

* **Indicatore nella barra del titolo:** Ogni finestra mostra un piccolo pallino (*dot*) nella barra del titolo. Passandoci sopra con il cursore si trasforma in una manopola (*knob*) che apre il pannello dei controlli per quella finestra.
  * Il pallino rimane pieno quando una modifica è attiva sulla finestra, per individuarla facilmente.
  * I pallini possono essere nascosti dalle impostazioni nella barra dei menu.
* **Scorciatoie da tastiera personalizzabili:**
  * `⌃ ⇧ D` (*Control + Shift + D*): apre i controlli per la finestra attiva.
  * `⌃ ⇧ D` (premuto due volte) oppure clic sull'icona nella **Barra dei menu**: applica le modifiche all'intero schermo.
  * La combinazione di tasti è liberamente personalizzabile dall'utente.

---

## 4. Architettura, Privacy e Prestazioni

* **Elaborazione 100% locale (On-Device):** Tutti i modelli AI per gli stili pittorici e il ridisegno delle finestre girano localmente sul Mac tramite **Apple Core ML** in tempo reale. Nessun dato o immagine dello schermo viene mai caricato nel cloud.
* **Gestione ottimizzata della memoria:** Uno stile pittorico attivo occupa tra i **100 MB e i 240 MB** di RAM e viene scaricato automaticamente dalla memoria circa un minuto dopo la disattivazione.
* **Permessi granulari:**
  * Le funzioni base (*Luce*, *Calore* e *Colore*) funzionano **senza alcun permesso di sistema**.
  * I filtri che ridisegnano la finestra (*E-reader*, *1-bit*, stili pittorici) e il rilevamento automatico dei video scuri richiedono il permesso di **Registrazione Schermo** esclusivamente per leggere il contenuto della finestra in tempo reale (nulla viene registrato o salvato).
* **Zero tracciamento:** Nessun account richiesto, nessuna telemetria e nessuna raccolta dati. L'app si connette a internet solo per verificare la chiave di licenza e controllare eventuali aggiornamenti (circa una volta al giorno, opzione disattivabile).

---

## 5. Requisiti, Prezzi e Disponibilità

* **Requisiti di sistema:** macOS 14 (Sonoma) o versioni successive.
* **Distribuzione:** Disponibile direttamente dal sito ufficiale (firmata e notarizzata da Apple). Non è presente sul Mac App Store perché utilizza API di gestione dello schermo non consentite dalle linee guida dello store.
* **Modello di prezzo:**
  * **Prova gratuita:** 24 ore con tutte le funzionalità sbloccate. Al termine della prova l'app resta utilizzabile per testare i controlli, ma le modifiche non rimangono attive una volta chiuso il pannello.
  * **Licenza a vita:** Acquisto singolo una tantum di **$9** (nessun abbonamento).
  * **Garanzia:** Rimborso completo entro 7 giorni senza domande.
* **Piattaforme future:** Le versioni per **Windows** e **Linux** sono attualmente in fase di sviluppo.