use super::{Item, LIMIT, Library, alias_char, tokens};
use crate::text::document::write_safely;
use std::io::Read;

const KEY: &str = "tror_snippets_v1";
const MAX: usize = 4 * 1024 * 1024;

fn examples() -> Vec<Item> {
    [
        (tr!("Условие в шаблоне"),"ocif","HTML (Twig)","OpenCart","{% if ${1:telephone} %}\n    <a href=\"tel:{{ ${1:telephone} }}\">\n        {{ ${2:text_contact} }}\n    </a>\n{% endif %}",true),
        (tr!("Перебор товаров"),"ocfor","HTML (Twig)","OpenCart","{% for ${1:product} in ${2:products} %}\n    <a href=\"{{ ${1:product}.href }}\">{{ ${1:product}.name }}</a>\n{% endfor %}",true),
        (tr!("Подключить шаблон"),"inc","HTML (Twig)","OpenCart","{% include \"${1:common/menu}.twig\" %}",false),
        (tr!("Строка перевода"),"oclang","PHP","OpenCart","$data['${1:text_contact}'] = $this->language->get('${1:text_contact}');",false),
        (tr!("Свойство страницы"),"bxprop","PHP",tr!("Битрикс"),"$APPLICATION->SetPageProperty('${1:title}', '${2:Заголовок}');",true),
        (tr!("Вызов чанка"),"chunk","PHP","MODX","$modx->getChunk('${1:productCard}', ${2:$data});",false),
        (tr!("Сетка карточек"),"grid","CSS","CSS","display: grid;\ngrid-template-columns: repeat(${1:3}, 1fr);\ngap: ${2:16px};",true),
        (tr!("Подключить стиль"),"wpstyle","PHP","WordPress","wp_enqueue_style('${1:theme}', get_stylesheet_uri());",false),
        (tr!("Обёртка HTML"),"wrapdiv","", "HTML","<div class=\"${1:container}\">\n    $SELECTION\n</div>",false),
    ].into_iter().map(|(name,trigger,language,category,body,favorite)|Item{name:name.into(),trigger:trigger.into(),language:language.into(),category:category.into(),body:body.into(),favorite}).collect()
}

fn validate(items: &[Item]) -> Result<(), String> {
    let mut keys = std::collections::HashSet::new();
    if items.len() > 1000 {
        return Err(tr!("В библиотеке может быть не более 1000 сниппетов").into());
    }
    for item in items {
        if [&item.name, &item.trigger, &item.category]
            .iter()
            .any(|s| s.trim().is_empty())
            || item.body.trim().is_empty()
        {
            return Err(tr!("Заполните название, сокращение, категорию и код").into());
        }
        if item.trigger.chars().count() > 32 || !item.trigger.chars().all(alias_char) {
            return Err(tr!(
                "До 32 символов. Разрешены буквы, цифры, точка, дефис и подчёркивание"
            )
            .into());
        }
        if [&item.name, &item.category, &item.language]
            .iter()
            .any(|s| s.chars().count() > 100 || s.chars().any(char::is_control))
            || item.body.len() > LIMIT
            || item.body.contains('\0')
        {
            return Err(tr!("Сниппет слишком большой").into());
        }
        if tokens()
            .captures_iter(&item.body)
            .filter(|c| c.get(1).is_some())
            .take(129)
            .count()
            > 128
        {
            return Err(tr!("В сниппете больше 128 полей").into());
        }
        if !keys.insert((&item.language, &item.trigger)) {
            return Err(tr!("Это сокращение уже используется для выбранного языка").into());
        }
    }
    if serde_json::to_vec_pretty(items)
        .map_err(|e| e.to_string())?
        .len()
        > MAX
    {
        return Err(tr!("Размер библиотеки не должен превышать 4 МБ").into());
    }
    Ok(())
}

pub(super) fn read(input: impl Read) -> Result<Vec<Item>, String> {
    let mut bytes = Vec::new();
    input
        .take(MAX as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX {
        return Err(tr!("Размер библиотеки не должен превышать 4 МБ").into());
    }
    let mut items: Vec<Item> = serde_json::from_slice(&bytes)
        .map_err(|_| tr!("Проверьте формат JSON библиотеки сниппетов").to_owned())?;
    for s in &mut items {
        s.body = s.body.replace("\r\n", "\n").replace('\r', "\n")
    }
    validate(&items)?;
    Ok(items)
}

impl Library {
    pub fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        let items = storage
            .and_then(|s| eframe::get_value::<Vec<Item>>(s, KEY))
            .filter(|items| validate(items).is_ok())
            .unwrap_or_else(examples);
        Self {
            items,
            ..Self::default()
        }
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, KEY, &self.items);
    }

    pub(super) fn commit(&mut self, edit: Option<usize>, mut item: Item) -> Result<(), String> {
        item.name = item.name.trim().to_owned();
        item.trigger = item.trigger.trim().to_owned();
        item.category = item.category.trim().to_owned();
        let mut next = self.items.clone();
        let index = edit.unwrap_or(next.len());
        if let Some(old) = next.get_mut(index) {
            *old = item
        } else {
            next.push(item)
        }
        validate(&next)?;
        self.items = next;
        self.selected = index;
        self.filter.clear();
        self.language.clear();
        self.category = None;
        self.form = None;
        self.note = tr!("Сниппет сохранён").into();
        Ok(())
    }

    pub(super) fn merge(&mut self, items: Vec<Item>) -> Result<(), String> {
        let mut next = self.items.clone();
        let total = items.len();
        for item in items {
            if !self
                .items
                .iter()
                .any(|s| s.language == item.language && s.trigger == item.trigger)
            {
                next.push(item)
            }
        }
        validate(&next)?;
        let added = next.len() - self.items.len();
        self.items = next;
        self.note = tf!(
            "Добавлено {}. Пропущено совпадений {}",
            "Added {}. Skipped duplicates {}",
            added,
            total - added
        );
        Ok(())
    }

    pub(super) fn transfer(&mut self, import: bool, ctx: &eframe::egui::Context) {
        if self.io.is_some() {
            return;
        }
        let picker = crate::system::picker::files().add_filter("JSON", &["json"]);
        let Some(path) = (if import {
            picker.pick_file()
        } else {
            picker.set_file_name("snippets.json").save_file()
        }) else {
            return;
        };
        let items = self.items.clone();
        let ctx = ctx.clone();
        self.note.clear();
        self.io = Some(std::thread::spawn(move || {
            let result = (|| {
                if import {
                    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
                    read(file).map(Some)
                } else {
                    let bytes = serde_json::to_vec_pretty(&items).map_err(|e| e.to_string())?;
                    write_safely(&path, &bytes).map_err(|e| e.to_string())?;
                    Ok(None)
                }
            })();
            ctx.request_repaint();
            result
        }));
    }

    pub fn poll(&mut self, ctx: &eframe::egui::Context) {
        let Some(job) = self.io.as_ref() else { return };
        if !job.is_finished() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        let Some(job) = self.io.take() else { return };
        let result = job
            .join()
            .unwrap_or_else(|_| Err(tr!("Не удалось обработать файл сниппетов").into()));
        match result {
            Ok(Some(items)) => {
                if let Err(e) = self.merge(items) {
                    self.note = e
                }
            }
            Ok(None) => self.note = tr!("Библиотека экспортирована").into(),
            Err(e) => self.note = e,
        }
    }
}
