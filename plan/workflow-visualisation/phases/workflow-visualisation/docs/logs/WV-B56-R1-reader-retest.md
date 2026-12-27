# Ticket triage | Second reading

Chrome, 1380 × 910. The Editor hint led me to Save and validate. I used it once on the unchanged “Ticket triage sample” draft. Revision 2 became valid revision 3 with zero published versions. Validation returned me to the top. I had to scroll past the source, agent, reviewer and Google Sheets sections to find Workflow map (01–03).

**Draft.** The diagram and the list below it show AI evaluating a ticket. I expanded Check conditions. The system handles the ticket automatically when department confidence is at least 0.8, urgent probability at most 0.75 and severity score at most 1.5. Otherwise a person reviews it. Accept and reject both end the workflow. The preview identified the role as Person without naming a reviewer (03–04).

**Separate automatic run.** In Ticket triage run d2464024 the highlighted path reached Automatic and succeeded. Nobody needed to act. I used Tab and Enter to expand Check conditions in Steps and routes as a list, then opened Activation 2 · latest. The rule and output both showed the automatic choice. The frozen inputs showed 0.8, 0.7 and 1.5 respectively. This run labels Evaluate as System and still calls the urgency field “noul”, which I could not interpret from the run alone (05–08).

**Return.** The attempt appeared at the top with Back to map immediately below its heading. Tab then Enter returned focus to the original activation link with the rule still open, at the same place in the list (06, 09). I could see the bottom of the diagram above the list.
