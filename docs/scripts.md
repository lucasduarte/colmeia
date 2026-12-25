# Scripts

A script is a list of steps that runs in one or more profiles. It opens the browser if needed and, if you ask
it to, closes only the ones it opened when it finishes. Within a single profile, scripts run one at a time.

## Getting started

- **Record:** use the browser, and every click, text entry, scroll, and page becomes a step, and so do Enter, Esc, and
  the up and down arrows inside a field. At the end, the script opens in the editor for you to check. Passwords are
  not recorded: `{{password}}`, from the Account tab, goes in their place. Card details are not recorded either: they
  become `{{card}}`, `{{expiry}}`, `{{expiry_month}}`, `{{expiry_year}}`, and `{{cvv}}`, which you fill in from a
  spreadsheet.
- **Ready-made scripts:** templates for logging in to an account, checking logins, visiting sites, collecting a list,
  filling out a form, watching a value, and taking screenshots. Replace the addresses and selectors with the ones for
  your site.
- **New script:** build one from scratch.

When you run a script, the **Without a window** options under **Window** run the profiles hidden. Profiles with a
password must already be open.

## Steps

| Group | Steps |
| --- | --- |
| Page | Go to address, wait for element, pause, scroll the page, take a screenshot, open tab, switch to tab, close tab |
| Elements | Click, type, press a key, choose from list, hover, upload file |
| Data | Extract data, save to spreadsheet, set variable, generate 2FA code, run JavaScript |
| Decisions and loops | If, repeat, repeat while, for each element, for each list item, exit the loop, skip to the next iteration, run another script, stop |

- Between one step and the next, **Pause** adds a wait right there, with the same duration as the last one you added.
  **Pause between all steps** fills in the whole script at once, including inside blocks and between the iterations of a
  loop. Each pause picks a random time between the minimum and the maximum; if they are equal, the time is fixed.
- **Switch to tab** and **Close tab** accept the tab's number in the window or part of its title or address. `#2` is the
  second of the script's own tabs: the one it started in is `#1`, and tabs that were already open do not count. `#p1` is
  the first one opened by a site. This is how recordings write them, so that the script works in any window.
- **Close tab** left blank closes the current tab and goes back to the previous one. Closing another tab does not leave
  the current one.
- If the browser is closed partway through, the script stops in that profile within about 3 seconds and says why.
- Click, type, choose, and extract wait up to 15 seconds for the element. Click and type also wait for it to become
  visible and enabled.
- If a notice covers the button, the click waits 3 seconds for it to go away. After that it clicks anyway, and the run
  log says what was on top.
- Some pages swap the field for another one when it receives the cursor, and the first letters are lost. The type step
  checks the field and, in that case, types the text again once.
- Date and time fields accept `12/25/2026` and `14:30`.
- **If** and **Repeat while**, with "exists" or "doesn’t exist", only count what is visible on the page.
- After a click or key press that opens another page or tab, the script waits for it to load and continues there.
- Page dialogs such as "Are you sure?" are accepted automatically while the script is running.
- **If it fails, continue with the next step** is under "More options" in each step. Without it, a failure stops the
  script in that profile and leaves a screenshot in the results folder.
- **Stop** marked **as a failure** always stops the script, even inside a step that tolerates errors.

## Selectors

| Example | What it finds |
| --- | --- |
| `#email`, `button[type=submit]` | CSS |
| `text=Log in` or `texto=Log in` | The element with that text; an exact match is preferred. Both prefixes work in every app language |
| `xpath=//a[2]` | XPath |
| `.product >> 3 >> h2` | The `h2` inside the third `.product` |
| `iframe[name=payment] >> #number` | The field inside a frame, even one from another site |

Frames have to appear in the selector. Components with their own DOM do not: `#email` finds the field inside them.
After `>>`, an XPath that starts with `/` is counted from the previous element.

## Variables

Write `{{name}}` in any field. Accents and capital letters do not matter. A name that does not exist stops the
step with an error, instead of typing `{{emial}}` into a site.

| Variable | Value |
| --- | --- |
| `{{profile}}`, `{{index}}`, `{{notes}}` | Profile name, its position in the run, and its notes |
| `{{username}}`, `{{password}}`, `{{key2fa}}` | From the profile's Account tab; they do not appear in the results unless the script saves them |
| `{{url}}`, `{{title}}` | From the current tab |
| `{{date}}`, `{{time}}` | From the computer |
| `{{random:1-100}}`, `{{pick:Hi\|Hello}}` | A number, or one of the texts |
| `{{iteration}}`, `{{element}}`, `{{item}}` | Inside a loop |
| `{{row}}` | Row number in the spreadsheet |

These names always work. When the app is in Portuguese, it shows Portuguese names instead, and those also work in every
language: `{{perfil}}`, `{{indice}}`, `{{notas}}`, `{{usuario}}`, `{{senha}}`, `{{chave2fa}}`, `{{titulo}}`, `{{data}}`,
`{{hora}}`, `{{aleatorio:1-100}}`, `{{sorteio:Hi|Hello}}`, `{{volta}}`, `{{elemento}}`, and `{{linha}}`. If a spreadsheet
has a column with the same name, the column is used.

"Extract data", "Set variable", "Generate 2FA code", and "Run JavaScript" create others. In JavaScript, the password
and the 2FA key are given to the code only if it asks for them, as in `vars.password` or `vars.key2fa`, or if the
words `senha` or `chave2fa` appear anywhere in it. Use `vars.email` or `vars["full name"]`, with the name in lowercase
and without accents. If the step fails or returns nothing, the variable is left empty instead of keeping the value
from the previous iteration.

"Set variable" with text on several lines creates a list, one line per item, to use in "For each list item".

"is greater than" and "is less than" understand `R$ 1.234,56`, `1,234.56`, `0,350`, and `87%`. Text with more than one
number, such as `3 of 10`, gives an error instead of picking one of them.

## Input spreadsheet

Chosen when you run or schedule a script. Accepts `.xlsx`, `.xls`, `.ods`, `.csv`, and `.txt`. The first row holds the
column names, and each column becomes a variable. In a `.txt` file, each line is the value of `{{text}}`.

- **One row per profile:** the first row goes to the first profile, and so on.
- **All rows, split up:** the script runs once per row, with the rows divided among the profiles. If one fails, the
  others continue.
- With a `profile` column, each row goes to the profile with that name, in both modes.

## Output spreadsheet

"Save to spreadsheet" gathers the rows from all profiles into one `.xlsx` in the run's folder. Each line of the field
describes a column:

```
Product = {{product}}
Price = {{price}}
```

Numbers are saved as numbers when there is no doubt. `1,299`, `00123`, and `10.50` stay as text, exactly as the site
showed them. The file appears when the run finishes. Until then, the rows are kept in `<name>.parcial.jsonl`, which
survives if the app is closed partway through.

An Excel cell holds up to 32,767 characters. Longer texts are cut in the spreadsheet, the run tells you so, and all the
rows are kept in full next to it, in `<name>.completo.jsonl`.

## Example: collecting every page of a store

```
1    Go to address            site.com/products
2    Repeat while             exists .product
2.1    For each element       .product
2.1.1    Extract data         {{element}} >> h2        save as product
2.1.2    Save to spreadsheet  products                 Product = {{product}}
2.2    If                     doesn’t exist text=Next
2.2.1    Exit the loop
2.3    Click                  text=Next
```

**Repeat while** stops after 100 iterations unless you raise the limit in the step.

## Schedules

Once, on certain days of the week, every month, or every N minutes, on the computer's clock, even after a trip that
changes its time zone. The app has to be open, but its window can be closed: **Keep running in the tray when the window
is closed**, in **API and settings**, is on by default.

- If it is more than 5 minutes late, the run is missed and the screen tells you. **Catch up if a run is missed** makes it
  run as soon as the app is open again.
- If the previous run has not finished yet, the new one is skipped.
- When a profile fails, Windows shows a notification with the reason. Together with **Stop** marked **as a failure**, this
  can be used to watch a price, as in the ready-made script.
- When you add profiles from a backup, the schedules come back turned off. When you replace everything, or restore into
  an empty app, they come back as they were: turn them off on one of the computers if both will stay in use.
