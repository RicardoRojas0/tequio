# ¿Sigue siendo SDD el mejor flujo para agentes de código?

Investigación S0 de `config-layer` · 2026-12-04

## Respuesta corta

No como flujo por defecto. La evidencia disponible apunta a que el SDD completo (varias fases con un documento por fase) compensa en tareas grandes, nuevas o de alto riesgo, y sobra en tareas pequeñas y correcciones de bugs. Lo que sí tiene respaldo consistente es una versión ligera: aclarar la intención antes de delegar, escribir criterios de aceptación que se puedan ejecutar y verificar el resultado con mecanismos que el agente no pueda saltarse.

La recomendación para `config-layer` está al final (sección 6). Es una propuesta: la decisión es tuya.

## 1. Qué evaluamos

**SDD** (Spec-Driven Development) tal como lo implementa Gentle-AI: explorar → proponer → especificar → diseñar → dividir en tareas → implementar → verificar → archivar, con aprobación humana entre fases (fuente: `~/opensource/gentle-ai/README.md:331`). Spec Kit (GitHub) y Kiro (AWS) siguen variantes del mismo esquema [F1].

Lo comparamos con cuatro alternativas:

- **SDD ligero:** el agente te entrevista, escribe una sola especificación con criterios de aceptación, construye en una sesión limpia y un revisor independiente lo contrasta con esa especificación. Es la forma de trabajar que usamos en este proyecto.
- **Planificar antes de codear:** el modo plan de Claude Code, sin documentos persistentes.
- **TDD guiado:** los tests actúan como especificación ejecutable.
- **Prompt directo con verificación:** sin especificación formal, pero con una comprobación que devuelve pasa o falla.

## 2. Cómo se hizo

- **Búsquedas:** índice de papers de Firecrawl (arXiv y otros) y búsqueda web, sobre 2024–2026.
- **Nivel de lectura:** cada fuente indica si leí el texto completo o una sección (**[completo]** / **[sección]**) o solo el resumen (**[resumen]**). Las cifras de las fuentes marcadas [resumen] vienen únicamente del abstract.
- **Tipo de evidencia:** revisado por pares (**RP**), preprint sin revisión (**PP**), documentación de proveedor (**PROV**) u opinión de practicante (**OP**).
- **Límite:** no es una revisión sistemática. Hice pocas búsquedas, solo en inglés, y puedo haber dejado fuera estudios relevantes.

## 3. Hallazgos sobre SDD

### 3.1 Cómo se usa en la práctica

El estudio más sólido que encontré es el de Carnegie Mellon [F2] (21 entrevistas, discusiones de Reddit y 266 repositorios de un corpus de 470.795 archivos de especificación):

- **Uso selectivo.** La mayoría lo usa según el tamaño de la tarea: para features grandes sí, para tareas pequeñas, bugs y scripts sueltos no. Una cita de Reddit recogida en el estudio: *"If you're using [an SDD framework] for smaller changes, you're going to have a bad time"*. Estiman que el 82,0 % de las especificaciones describen features nuevas.
- **Más fiabilidad, pero sin poder aislarla.** La mayoría dice que el agente trabaja de forma más fiable con especificaciones, pero no pueden separar ese efecto de la mejora de los modelos. Un equipo concluyó: *"We couldn't prove it improved the code"*.
- **El coste se traslada a la planificación.** Un equipo citado en el estudio midió entre 2 y 3 veces más tokens y alrededor del doble de tiempo frente al prompt directo. *Esta cifra es una cita de Reddit (R41), no una medición controlada.*
- **Deriva y obsolescencia.** El agente se aparta de la especificación al implementar, y la especificación se queda desactualizada cuando el código cambia. El 81,5 % de los archivos de especificación tiene un solo commit.
- **Casi nadie usa una herramienta tal cual.** La mayoría añade sus propias skills, capas o forks. "Construir mi propia herramienta de SDD" fue el código más frecuente en Reddit.
- **El beneficio para equipos depende de los roles.** Aparece cuando la especificación circula entre roles distintos (producto y desarrollo). Para un desarrollador solo, el beneficio es con el agente, no con otras personas.

### 3.2 Un flujo SDD con puertas en Claude Code

Un estudio de 9 features en 7 proyectos con Claude Code [F3]: un revisor marca problemas, un ejecutor solo puede tocar archivos declarados y hay comprobaciones de inventario de archivos.

- **Lo que se completó:** 5 de 9 features terminaron, y 288 de 581 tareas planificadas se marcaron como hechas.
- **El revisor encontró defectos de forma consistente:** hubo hallazgos bloqueantes en la primera revisión de 15 de 20 artefactos. Los más frecuentes fueron afirmaciones técnicas sin prueba, criterios de aceptación subjetivos y verificaciones que no se pueden ejecutar tal como están escritas.
- **Punto débil:** el orquestador, que ejecuta y juzga sus propias comprobaciones. Detuvo el trabajo solo en 4 de los 11 casos que él mismo marcó.
- **Coste de la revisión:** en 3 de los proyectos, las re-revisiones consumieron el 75,3 % de los tokens del revisor.
- **Límites que reconocen los autores:** sin grupo de control, los mismos autores diseñaron y usaron el flujo, y no permite conclusiones causales.

### 3.3 Mejoras al pipeline de SDD

- **Spec Kit Agents [F4]:** añadir hooks que anclan cada fase en el repositorio mejora la calidad juzgada en +0,15 sobre 5 (+3 %), con p < 0,05. Es una mejora pequeña.
- **SpecFirst [F5]:** en programas construidos desde cero, separar una fase de especificación antes de implementar sube la tasa de tests pasados entre 6,9 % y 21,3 %.
- **SatisFix [F6]:** los agentes a veces eligen una implementación que no cumple un requisito y la justifican. Hacer que reporten esas decisiones y las contrasten con la tarea mejora pass@1 en 5,09 % (DeepSWE) y 7,06 % (subconjunto difícil de SWE-bench Pro).

### 3.4 Opinión de practicantes

Böckeler, de Thoughtworks [F1], probó Kiro, Spec Kit y Tessl. Con Kiro, un bug pequeño se convirtió en 4 historias de usuario con 16 criterios de aceptación ("un mazo para partir una nuez"). Con Spec Kit, en una feature mediana, sintió que en el mismo tiempo la habría implementado con un asistente normal y con más control. Su conclusión: *"I'd rather review code than all these markdown files"*. Una buena herramienta tendría que ofrecer varios flujos según el tamaño de la tarea.

## 4. Hallazgos sobre las alternativas

### 4.1 TDD: tests como especificación

- **Nivel función:** dar tests además del enunciado mejora los resultados de GPT-4 y Llama 3 en MBPP y HumanEval [F7].
- **Nivel clase:** el TDD iterativo mejora la corrección de clases completas entre 12 y 26 puntos absolutos [F8].
- **Repositorio:** TENET alcanza 69,08 % en RepoCod con Claude Sonnet 4, +9,49 puntos [F9].
- **Aplicaciones web full-stack:** en un estudio controlado, TDD mejora la precisión entre 15,5 y 23,7 puntos con modelos suficientemente capaces [F10].
- **Con intervención humana:** con 15 programadores, validar la intención mediante tests mejoró su capacidad de evaluar el código generado y redujo la carga cognitiva [F11].
- **Riesgo:** un agente puede ajustarse a los tests visibles y dejar sin implementar parte del comportamiento esperado. Regenerar tests durante el desarrollo reduce ese riesgo [F12].

### 4.2 Verificación determinista frente a instrucciones

La guía oficial de Claude Code [F13] distingue entre:

- **Instrucciones no deterministas** (prompt, `CLAUDE.md`, skills): el modelo las sigue casi siempre, pero sin garantía.
- **Controles deterministas** (hooks, reglas de denegación, tests, CI): el harness los aplica siempre.

Recomienda dar a Claude "una comprobación que devuelva pasa o falla", pedir evidencia (el comando y su salida) y, para reglas sin excepciones, usar un hook o una regla de denegación en lugar de más énfasis en `CLAUDE.md`. Para tareas poco definidas propone exactamente el SDD ligero: pedirle que te entreviste, escribir `SPEC.md`, construir en una sesión limpia y revisar contra `SPEC.md` con un subagente.

Esto coincide con el punto débil observado en [F3]: los controles que el modelo se aplica a sí mismo fallaron más que los mecánicos.

### 4.3 Planificar antes de codear (sin documentos)

No encontré estudios controlados con agentes actuales en repositorios reales que comparen el modo plan con SDD completo o con el prompt directo. La guía oficial [F13] recomienda el modo plan y la entrevista previa, pero eso es recomendación de proveedor, no evidencia experimental.

### 4.4 Archivos de contexto (CLAUDE.md / AGENTS.md)

No son un flujo de trabajo, pero afectan directamente a los componentes de persona y skills de `config-layer`:

- **Éxito y coste:** los archivos de contexto no mejoran en general la tasa de éxito y aumentan el coste de inferencia más de un 20 %. Las instrucciones se siguen bien; los resúmenes del repositorio no ayudan [F14].
- **Por qué fallan los agentes:** en una ablación con Claude Code y Codex, la estrategia de contexto no cambió la corrección de forma medible. Los fallos venían de habilidad de implementación, no de falta de conocimiento del repositorio [F15].
- **Instrucciones obsoletas:** una instrucción desactualizada se sigue igual, añade coste y ningún agente la corrigió [F16].

## 5. Comparación

| Enfoque | Evidencia | Cuándo conviene | Cuándo sobra | Coste principal |
|---|---|---|---|---|
| SDD completo | Mixta: fiabilidad percibida, sin efecto aislado [F2]; mejoras pequeñas al pipeline [F4] | Features nuevas y grandes, alto riesgo, varios roles involucrados [F2] | Bugs, tareas pequeñas, scripts, hotfixes [F1][F2] | De 2 a 3 veces más tokens según un reporte (anecdótico) [F2]; revisar mucho Markdown [F1]; especificaciones obsoletas [F2] |
| SDD ligero | Recomendación de proveedor [F13]; aclarar la intención antes de delegar es el beneficio individual descrito en [F2] | Tareas medianas o ambiguas | Cambios triviales | Una ronda de preguntas y un documento |
| Planificar sin documentos | No se encontró evidencia controlada | Exploración, cambios medianos | — | Bajo |
| TDD guiado | La más consistente en benchmarks [F7]–[F10] | Cuando el comportamiento se puede expresar en tests | Trabajo exploratorio o de UI difícil de testear | Escribir o revisar tests; sobreajuste a los tests [F12] |
| Prompt directo con verificación | Recomendación de proveedor [F13]; los controles deterministas fallan menos que los autoaplicados [F3] | Bugs y tareas pequeñas | Cuando no está clara la intención | Bajo |

## 6. Recomendación para `config-layer` (pendiente de tu decisión)

1. **No empaquetar el SDD completo de Gentle-AI.** Encaja con un uso ocasional en features grandes, y [F2] muestra que casi todos acaban personalizándolo de todos modos.
2. **Incluir una sola skill de SDD ligero**, invocable bajo demanda: entrevista → `SPEC.md` con criterios de aceptación ejecutables → construcción → revisión contra la especificación por un subagente limpio. Es tu forma de trabajar actual, y la respaldan [F13] y el beneficio individual descrito en [F2].
3. **Priorizar la verificación determinista sobre las instrucciones.** Los permisos (S5) ya son deterministas. Los hooks (por ejemplo un `Stop` hook que ejecute los tests) no están entre los componentes que elegiste; según [F3] y [F13] son el control más fiable. **Decisión para ti:** ¿añadimos "hooks" como componente?
4. **Mantener la persona corta.** Según [F14]–[F16], cada línea cuesta tokens en todas las sesiones y no mejora el éxito por sí sola. Solo debe incluir lo que el agente no puede deducir del código.

## 7. Lo que no se pudo verificar

- No encontré un experimento controlado que compare SDD completo, SDD ligero y prompt directo sobre las mismas tareas con agentes actuales.
- La cifra de "2 a 3 veces más tokens" es un testimonio citado en [F2], no una medición.
- De la mayoría de los papers solo leí el resumen. Solo leí secciones de [F1], [F2], [F3] y [F13].
- El abstract indexado de [F2] y su texto completo coinciden en la versión v5. Las versiones v1 a v3 de ese mismo número de arXiv eran otro paper (SpecMine), que en la v5 quedó como apéndice.

## Fuentes

| # | Fuente | Fecha | Tipo | Lectura |
|---|---|---|---|---|
| F1 | Böckeler, B. *Understanding Spec-Driven-Development: Kiro, spec-kit, and Tessl.* martinfowler.com — <https://martinfowler.com/articles/exploring-gen-ai/sdd-3-tools.html> | 2025-10-15 | OP | [sección] definición, herramientas, observaciones |
| F2 | Agarwal, Singhal, Macvean, Vasilescu, Breaux. *Spec-Driven Development as Prescribed and as Practiced.* arXiv:2608.25202v5 — <https://arxiv.org/html/2608.25202v5> | 2026-11-16 (v5) | PP | [sección] Hallazgos 2–12 |
| F3 | Abdo, Brom. *A Gated Spec-Driven Workflow: An Audit-Trail Study of Coding-Agent Work.* arXiv:2611.05094 — <https://arxiv.org/abs/2611.05094> | 2026-11-03 | PP | [sección] resultados, amenazas a la validez, conclusión |
| F4 | Taghavi, Bhavani. *Spec Kit Agents: Context-Grounded Agentic Workflows.* arXiv:2604.05278 — <https://arxiv.org/abs/2604.05278> | 2026-04-07 | PP | [resumen] |
| F5 | Chen et al. *SpecFirst: Behavioral Specification Elicitation as a First-Class Step…* arXiv:2607.27167 — <https://arxiv.org/abs/2607.27167> | 2026-07-29 | PP | [resumen] |
| F6 | Wang, Zhang. *Eliciting and Mitigating Specification Satisficing in Coding Agents.* arXiv:2611.16289 — <https://arxiv.org/abs/2611.16289> | 2026-11-12 | PP | [resumen] |
| F7 | Mathews, Nagappan. *Test-Driven Development for Code Generation.* arXiv:2402.13521 — <https://arxiv.org/abs/2402.13521> | 2024-02-21 | PP | [resumen] |
| F8 | Liang et al. *Scaling Test-Driven Code Generation from Functions to Classes.* arXiv:2602.03557 — <https://arxiv.org/abs/2602.03557> | 2026-02-03 | PP | [resumen] |
| F9 | Hu et al. *TENET: One Step Toward Test-Driven Development for Repository-Level Code Generation.* arXiv:2509.24148 — <https://arxiv.org/abs/2509.24148> | 2025-09 (según ID de arXiv) | PP | [resumen] |
| F10 | Wan et al. *From Runnable to Shippable: Multi-Agent TDD for Full-Stack Web Applications.* doi:10.1145/3832783.3834388 — <https://arxiv.org/abs/2605.17242> | 2026-09-16 | RP (ACM, según DOI) | [resumen] |
| F11 | Fakhoury et al. *LLM-Based Test-Driven Interactive Code Generation: User Study and Empirical Evaluation.* arXiv:2404.10100 — <https://arxiv.org/abs/2404.10100> | 2024-04-15 | PP | [resumen] |
| F12 | Kato. *GTDD: Generative Test-Driven Development for AI Coding Agents with Adversarial Testing.* arXiv:2610.02952 — <https://arxiv.org/abs/2610.02952> | 2026-10-02 | PP | [resumen] |
| F13 | Anthropic. *Best practices for Claude Code.* — <https://code.claude.com/docs/en/best-practices> | consultada 2026-12-04 | PROV | [sección] |
| F14 | Gloaguen et al. *Evaluating AGENTS.md: Are Repository-Level Context Files Helpful for Coding Agents?* arXiv:2602.11988 — <https://arxiv.org/abs/2602.11988> | 2026-06-23 | PP | [resumen] |
| F15 | Khatri. *Do Context Files Help Coding Agents? A Two-Agent Ablation Study on Real Repositories.* doi:10.18653/2026.realm-1.5 — <https://arxiv.org/abs/2607.27250> | 2026-07-28 | RP (taller REALM, según DOI) | [resumen] |
| F16 | Mehtiyev et al. *When Instruction Files Go Stale: Documentation Debt and Hidden Cost in Coding Agents.* arXiv:2611.09802 — <https://arxiv.org/abs/2611.09802> | 2026-11-06 | PP | [resumen] |

Las fechas de arXiv son las de creación según el índice consultado, salvo cuando se indica otra cosa.
