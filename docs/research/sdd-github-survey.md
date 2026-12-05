# Cómo resuelven el flujo de trabajo los proyectos de GitHub

Investigación S0b de `config-layer` · 2026-12-04 · complementa [sdd-sota.md](sdd-sota.md)

## Respuesta corta

Los proyectos más populares están convergiendo hacia lo que indicaba la evidencia de S0. Adaptan el flujo al tamaño de la tarea (Superpowers, BMAD, Spec Kit, OpenSpec), revisan contra la especificación y meten TDD en el flujo. Pero casi todos imponen ese flujo con instrucciones (skills y prompts), no con controles deterministas. En S0 ese era el punto débil.

Las quejas más comentadas sobre el flujo en sí son tres:

- **Exceso de texto y de tokens:** Spec Kit #75, BMAD #511 y la advertencia de la propia documentación de Conductor.
- **Preguntas que no aportan:** Superpowers #2530, el issue de flujo más comentado de la muestra, con 50 comentarios.
- **Planes que dejan al implementador sin decisiones que tomar:** Superpowers #895.

## 1. Método

- **Muestra:**
  - Los repositorios con más estrellas en `gh search repos "spec-driven development" --sort stars`.
  - Más los que acordamos: Spec Kit, BMAD, Superpowers, Gentle-AI y Kiro.
  - Más Task Master, que apareció como flujo popular de tareas para Claude Code.
- **Cifras:** salen de `gh api repos/<repo>`, consultado el 2026-12-05 a las 01:51 UTC (2026-12-04 en hora local). El campo `open_issues_count` de GitHub suma issues y PRs abiertos.
- **"Mejores comentarios":**
  - `gh search issues --repo <repo> --sort comments --order desc` para los issues más comentados.
  - Más búsquedas por palabra clave (`overhead`, `verbose`, `tokens`, `small changes`, `slow`), ordenadas por número de comentarios.
  - Leí completos el cuerpo y los primeros comentarios de 7 issues (sección 4).
- **Flujo de cada proyecto:** lo saqué de su README (`gh api repos/<repo>/readme`). No instalé ni ejecuté ninguna herramienta.
- **Límites:**
  - No revisé GitHub Discussions, solo issues.
  - De Kiro y Agent OS el README describe poco el flujo; para Kiro uso la descripción de S0 [F1].
  - Las búsquedas por palabra clave dependen de los términos elegidos.

## 2. Tabla comparativa

| Proyecto | Estrellas | Último push | Fases del flujo | Agentes | Aprobación humana | Verificación | ¿Se adapta al tamaño? |
|---|---|---|---|---|---|---|---|
| [obra/superpowers](https://github.com/obra/superpowers) | 332.855 | 2026-11-28 | brainstorming → worktree → plan → ejecución → cierre de rama | Subagente nuevo por tarea con revisión tras cada una, o ejecución en la misma sesión | Sí: apruebas el diseño y das el "go" | TDD obligatorio (borra el código escrito antes del test); revisión en dos pasos (cumplimiento de la especificación y calidad); `verification-before-completion` | Sí: "Small changes get agreed in chat; projects get a written design document" |
| [github/spec-kit](https://github.com/github/spec-kit) | 153.823 | 2026-12-04 | constitution → specify → plan → tasks → implement → converge | No lo detalla el README | Sí: "reviewing each result before continuing" | `converge` hasta que devuelve `Converged`; la extensión de bugs da un veredicto `verified`/`partial`/`failed` | Parcial: procesos separados para features, bugs y evaluación de ideas |
| [Fission-AI/OpenSpec](https://github.com/Fission-AI/OpenSpec) | 76.430 | 2026-12-05 | (explore) → propose → apply → archive | No lo detalla el README | Implícita: "agree on what to build before any code is written" | `openspec-verify-change` solo en el perfil ampliado | Sí, por diseño: "fluid not rigid", "no rigid phase gates" |
| [gsd-build/get-shit-done](https://github.com/gsd-build/get-shit-done) → [open-gsd/gsd-core](https://github.com/open-gsd/gsd-core) | 64.083 (archivado) → 12.059 | 2026-05-31 → 2026-12-05 | discuss → plan → execute → verify → ship, por fase | Ejecutores en paralelo, cada uno con contexto nuevo de 200k tokens | Sí, en la fase discuss | Paso "Verify": "walk through what was built; diagnose and fix before declaring done" | No lo indica el README |
| [bmad-code-org/BMAD-METHOD](https://github.com/bmad-code-org/BMAD-METHOD) | 56.204 | 2026-12-04 | Vía rápida: build y verify. Vía completa: aclarar → planificar y diseñar → dividir → construir y verificar | Agente coordinador ("Chief of Staff") más especialistas con personaje | Sí: "keeps you in control" | Verify en ambas vías; módulo opcional de tests; "BMad Loop" como orquestador determinista opcional | Sí: "Small changes go straight to `bmad-build` in one step" |
| [eyaltoledano/claude-task-master](https://github.com/eyaltoledano/claude-task-master) | 28.593 | 2026-12-02 | PRD → tareas → siguiente tarea, vía servidor MCP | Modelos principal, de investigación y de respaldo | No lo indica la parte leída | No lo indica la parte leída | No lo indica la parte leída |
| [Gentleman-Programming/gentle-ai](https://github.com/Gentleman-Programming/gentle-ai) | 9.766 | 2026-12-04 | explore → propose → spec → design → tasks → apply → verify → archive | Agentes por fase | Sí, en cada punto de decisión | `verify` independiente; TDD estricto opcional | Lo recomienda para trabajo ambiguo, "for a bug fix… it's overhead" |
| [buildermethods/agent-os](https://github.com/buildermethods/agent-os) | 5.673 | 2026-10-07 | Descubrir e inyectar estándares del código; "Shape Spec" | No lo indica el README | No lo indica el README | No lo indica el README | No lo indica el README |
| [kirodotdev/Kiro](https://github.com/kirodotdev/Kiro) | 4.523 | 2026-11-23 | requirements → design → tasks [S0 F1] | IDE de código cerrado; el repo es para issues | Sí, por documento | Tareas trazadas a requisitos [S0 F1] | No: un bug pequeño acabó en 16 criterios de aceptación [S0 F1] |
| [gemini-cli-extensions/conductor](https://github.com/gemini-cli-extensions/conductor) | 3.844 | 2026-09-01 | contexto (una vez) → track (`spec.md` + `plan.md`) → implementar | No lo indica el README | Sí: "Review plans before code is written" | Revisión contra las guías y el plan; TDD como preferencia configurable | No: un solo flujo para "feature or bug" |

## 3. Temas más repetidos en los issues

**3.1 Integración, instalación y compatibilidad (el tema dominante).** En 6 de los 10 repositorios (Superpowers, Spec Kit, GSD, BMAD, Task Master y Kiro), la mayoría de los 8 issues más comentados tratan de instalar la herramienta o integrarla con un agente concreto, no del flujo:

- BMAD #285 (41 comentarios) y #320 (31).
- Task Master #187 (42) y #1039 (31).
- Spec Kit #1414 (79).
- Kiro #413 (162).

Un caso directamente relevante para `config-layer`: en GSD #803 (35 comentarios), las preguntas de la fase discuss se respondían solas. La causa resultó ser una regresión de Claude Code 2.1.63, no de GSD. Una capa de configuración depende de los formatos y del comportamiento de Claude Code, que cambian.

**3.2 Exceso de texto y tokens.**

- **Spec Kit #75 (26 comentarios), *"SpecKit creates the illusion of work, generating a bunch of text"*:** archivos que ignoran la estructura del proyecto, cientos de tests innecesarios y sobreingeniería. Un comentario coincide: *"for smaller changes, speckit is overkill"*.
- **BMAD #511 (9), *"big tokens cost"*:** el agente de desarrollo relee archivos repetidos en cada fase.
- **Superpowers #512 (17):** el plan en un solo archivo con todo el código gasta muchos tokens.
- **Superpowers #743 (27), *"slowness in responses since using the skill"*:** solo leí el título.
- **Documentación de Conductor:** advierte del aumento del consumo de tokens.

**3.3 Las preguntas al humano: valiosas, pero solo si son pertinentes.**

- **Superpowers #2530 (50 comentarios):** la v7 obliga al modelo a hacer preguntas durante el brainstorming, que a menudo resultan triviales o fuera de contexto. Ejemplo: preguntar *"How was your experience making that change?"* al pedir implementar la parte B de una especificación. Los comentarios piden preguntas útiles con opciones sugeridas: *"The questions are the point of brainstorming. And the question is pointless because the context is already…"*.

**3.4 Planes demasiado detallados.**

- **Superpowers #895 (24):** el plan incluye el código completo, así que el ejecutor solo copia y pega y no puede adaptarse cuando algo cambia.
- **Respuesta del mantenedor:** es intencional, para poder usar modelos más baratos como implementadores, y sus evaluaciones de alternativas *"so far, the outcomes are all worse"*.
- **Alternativa de la comunidad:** pasos de plan a nivel de intención (el fork de marostr).
- **Pregunta de un usuario:** *"If I can point a weaker model at some highly specified plan, why not just have the plan write the code itself?"*.

**3.5 Demasiadas skills compiten por la atención del agente.**

- **OpenSpec #611 (9):** *"why bloat context with 10 openspec skills?"*. El mantenedor responde que las skills se cargan de forma progresiva y el coste en tokens es mínimo. Otro usuario aclara que el problema no son los tokens sino la *"decision surface area"*: con 15 skills, el modelo usa menos las suyas propias.

## 4. Issues leídos en detalle

| Issue | Comentarios | Fecha | Tema |
|---|---|---|---|
| [obra/superpowers#2530](https://github.com/obra/superpowers/issues/2530) | 50 | 2026-10-16 | Preguntas del brainstorming |
| [obra/superpowers#895](https://github.com/obra/superpowers/issues/895) | 24 | 2026-03-23 | Plan con demasiado detalle |
| [obra/superpowers#512](https://github.com/obra/superpowers/issues/512) | 17 | 2026-02-20 | Eficiencia en tokens del plan |
| [github/spec-kit#75](https://github.com/github/spec-kit/issues/75) | 26 | 2025-09-08 | "Illusion of work" |
| [Fission-AI/OpenSpec#611](https://github.com/Fission-AI/OpenSpec/issues/611) | 9 | 2026-01-28 | Cantidad de skills |
| [gsd-build/get-shit-done#803](https://github.com/gsd-build/get-shit-done/issues/803) | 35 | 2026-02-28 | Preguntas autorrespondidas (regresión de Claude Code) |
| [bmad-code-org/BMAD-METHOD#511](https://github.com/bmad-code-org/BMAD-METHOD/issues/511) | 9 | 2025-08-22 | Coste en tokens |

Del resto de issues citados solo leí el título y el número de comentarios.

Una nota sobre Gentle-AI: sus issues más comentados (hasta 405 comentarios, por ejemplo #4571) tratan sobre su sistema interno de revisión, y algunos se titulan "[Automated provider defect]". No los leí, así que no saco conclusiones sobre ellos.

## 5. Contraste con la evidencia de S0

**Dónde coinciden:**

1. **Adaptar el flujo al tamaño de la tarea.** Superpowers, BMAD, Spec Kit y OpenSpec separan cambios pequeños de proyectos grandes. Es lo que observaron [S0 F2] y [S0 F1]. Kiro y Conductor, con un solo flujo, son los que reciben la crítica de "mazo para una nuez".
2. **Revisar contra la especificación como paso aparte.** Superpowers, Conductor y Spec Kit lo hacen, igual que recomienda Anthropic [S0 F13].
3. **TDD dentro del flujo.** Superpowers lo exige y Conductor y Gentle-AI lo ofrecen como opción. Es la alternativa con evidencia más consistente en S0 [F7–F10].
4. **El coste en tokens es real.** Lo confirman los issues de la sección 3.2 y la advertencia de Conductor, como reportaba [S0 F2].

**Dónde la contradicen o la matizan:**

1. **Controles por instrucción.** Superpowers declara *"Mandatory workflows, not suggestions"*, pero lo impone con skills, que son instrucciones no deterministas [S0 F13]. Solo BMAD (el orquestador "BMad Loop") y GSD (scripts propios) mencionan piezas deterministas. En S0, los controles autoaplicados fueron el punto débil [S0 F3].
2. **Un subagente por tarea.** Superpowers y GSD delegan cada tarea en un contexto nuevo. Anthropic dice que delegar la misma tarea no mejora la respuesta [S0 F13]. El motivo que dan estos proyectos es otro: poder usar modelos más baratos y aislar el contexto (Superpowers #895, GSD Core). No encontré evidencia de que eso mejore la calidad; sí se reporta más consumo de tokens.
3. **Planes con el código incluido.** Esa es la apuesta de Superpowers, mientras que [S0 F2] encontró que el detalle de implementación hace que las especificaciones se desactualicen. El mantenedor dice que sus evaluaciones favorecen su diseño, pero no las vi publicadas en lo que leí.

## 6. Implicaciones para la skill de SDD ligero (pendientes de tu decisión)

- **Dos vías según el tamaño:** acordar en el chat para cambios pequeños y `SPEC.md` para trabajo grande o ambiguo, como Superpowers y BMAD.
- **Preguntas solo sobre lo que no se puede deducir** del contexto, con opciones sugeridas (lección de #2530).
- **Especificación a nivel de intención y criterios de aceptación**, sin código dentro (#895 y [S0 F2]).
- **Pocas skills**, para no competir con las tuyas (#611).
- **Verificación final determinista** (tests o un hook), en vez de confiar en la skill.
- **Pensar desde ya en los cambios de Claude Code** (GSD #803): `config-layer` debería poder detectar cuándo cambia el formato que escribe. Es candidato para el `doctor` de S1.
