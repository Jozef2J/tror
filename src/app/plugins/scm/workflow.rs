use super::*;
type Events = Vec<(String, Value)>;

fn range(s: &str) -> Option<(usize, usize, &str, &str)> {
    let mut offset = 0;
    let mut start = None;
    let mut middle = None;
    let mut ours_end = None;
    for line in s.split_inclusive('\n') {
        let end = offset + line.len();
        if line.starts_with("<<<<<<< ") {
            start = Some((offset, end));
            middle = None;
            ours_end = None;
        } else if start.is_some() && line.starts_with("||||||| ") {
            ours_end = Some(offset);
        } else if start.is_some() && line.trim_end() == "=======" {
            middle = Some(end);
            ours_end.get_or_insert(offset);
        } else if line.starts_with(">>>>>>> ")
            && let (Some((from, a)), Some(b), Some(c)) = (start, ours_end, middle)
            && a <= b
            && b <= c
        {
            return Some((from, end, &s[a..b], &s[c..offset]));
        }
        offset = end;
    }
    None
}

fn merge(ui: &mut Ui, pal: &Palette, node: &Value, state: &Value, out: &mut Events) {
    let original = text(state, "original");
    let path = text(state, "path");
    let id = egui::Id::unique((
        "git_merge",
        text(node, "root"),
        &path,
        text(state, "stages"),
        &original,
    ));
    let mut result = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| original.clone());
    let mut close = false;
    let modal=egui::Modal::new(id.with("modal")).show(ui.ctx(),|ui|{
        let size=ui.ctx().content_rect().size();
        ui.set_width((size.x-64.0).clamp(250.,1200.));
        ui.add(egui::Label::new(RichText::new(&path).strong()).truncate());
        let notice=text(node,"notice");
        if !notice.is_empty(){ui.colored_label(pal.warn,notice);}
        ui.columns(3,|cols|{
            for (i,(key,label)) in [("ours",tr!("Наша версия")),("base",tr!("Общая база")),("theirs",tr!("Их версия"))].into_iter().enumerate(){
                let col=&mut cols[i];
                col.strong(label);
                egui::ScrollArea::both().id_salt((id,key)).auto_shrink(false).max_height((size.y*0.25).min(320.)).show(col,|ui|{
                    ui.monospace(text(state,key));
                });
            }
        });
        ui.separator();
        ui.horizontal_wrapped(|ui|{
            ui.strong(tr!("Результат"));
            if let Some((from,to,ours,theirs))=range(&result){
                let mut replacement=None;
                if ui.button(tr!("Наш блок")).clicked(){replacement=Some(ours.to_owned());}
                if ui.button(tr!("Их блок")).clicked(){replacement=Some(theirs.to_owned());}
                if ui.button(tr!("Оба блока")).clicked(){replacement=Some(format!("{ours}{theirs}"));}
                if let Some(v)=replacement{result.replace_range(from..to,&v);}
            }
            if ui.button(tr!("Начать заново")).clicked(){result.clone_from(&original);}
        });
        if let Some((_,_,ours,theirs))=range(&result) {
            ui.columns(2,|cols|{
                for (i,s) in [ours,theirs].into_iter().enumerate(){
                    egui::ScrollArea::both().id_salt((id,"block",i)).max_height(70.0).show(&mut cols[i],|ui|{ui.monospace(s);});
                }
            });
        }
        egui::ScrollArea::vertical().id_salt((id,"result")).max_height((size.y*0.28).max(70.)).show(ui,|ui|{
            ui.add(egui::TextEdit::multiline(&mut result).code_editor().desired_width(f32::INFINITY).desired_rows(5));
        });
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(range(&result).is_none(),egui::Button::new(tr!("Перенести результат в редактор"))).clicked(){
                out.push(("merge_result".into(),json!({"path":path,"stages":state["stages"],"original":original,"result":result})));
            }
            close=ui.button(tr!("Отмена")).clicked();
        });
    });
    if close || modal.should_close() {
        out.push(("merge_close".into(), Value::Null));
        ui.data_mut(|d| d.remove::<String>(id));
    } else {
        ui.data_mut(|d| d.insert_temp(id, result));
    }
}

fn plan(ui: &mut Ui, pal: &Palette, node: &Value, state: &Value, out: &mut Events) {
    let id = egui::Id::unique((
        "git_plan",
        text(node, "root"),
        text(state, "branch"),
        text(state, "head"),
        text(state, "base"),
    ));
    let mut rows = ui
        .data(|d| d.get_temp::<Vec<Value>>(id))
        .unwrap_or_else(|| list(state, "rows"));
    let mut close = false;
    let modal=egui::Modal::new(id.with("modal")).show(ui.ctx(),|ui|{
        let size=ui.ctx().content_rect().size();
        ui.set_width((size.x-64.).clamp(280.,800.));
        ui.heading(format!("Rebase · {}",text(state,"branch")));
        ui.colored_label(pal.warn,tr!("Порядок от старых коммитов к новым. Rebase перепишет историю ветки."));
        ui.label(tr!("edit остановит rebase для правки, squash объединит сообщения, fixup оставит предыдущее, drop исключит коммит."));
        let mut swap=None;
        let count=rows.len();
        egui::ScrollArea::vertical().max_height(size.y*0.55).show(ui,|ui|{
            for (i,row) in rows.iter_mut().enumerate(){
                ui.horizontal(|ui|{
                    if ui.add_enabled(i>0,egui::Button::new("↑")).clicked(){swap=Some((i,i-1));}
                    if ui.add_enabled(i+1<count,egui::Button::new("↓")).clicked(){swap=Some((i,i+1));}
                    let mut action=text(row,"action");
                    egui::ComboBox::from_id_salt((id,i)).width(80.).selected_text(&action).show_ui(ui,|ui|{
                        for command in ["pick","edit","squash","fixup","drop"]{
                            ui.selectable_value(&mut action,command.into(),command);
                        }
                    });
                    row["action"]=json!(action);
                    ui.monospace(text(row,"hash").chars().take(8).collect::<String>());
                    let title=text(row,"title");
                    ui.add(egui::Label::new(&title).truncate()).on_hover_text(title);
                });
            }
        });
        if let Some((a,b))=swap{rows.swap(a,b);}
        ui.horizontal(|ui|{
            let valid=rows.iter().find(|v|v["action"]!="drop").is_some_and(|v|v["action"]=="pick"||v["action"]=="edit");
            if ui.add_enabled(valid,egui::Button::new(tr!("Начать rebase"))).clicked(){
                let mut v=state.clone();
                v["rows"]=json!(rows);
                v["op"]=json!("start");
                out.push(("plan_run".into(),v));
            }
            close=ui.button(tr!("Отмена")).clicked();
        });
    });
    if close || modal.should_close() {
        out.push(("plan_close".into(), Value::Null));
        ui.data_mut(|d| d.remove::<Vec<Value>>(id));
    } else {
        ui.data_mut(|d| d.insert_temp(id, rows));
    }
}

pub(super) fn show(ui: &mut Ui, pal: &Palette, node: &Value, out: &mut Events) {
    let op = text(node, "operation");
    if op == "rebase" || op == "merge" {
        ui.horizontal_wrapped(|ui| {
            ui.strong(&op);
            for (cmd, label) in [
                ("continue", tr!("Продолжить")),
                ("skip", tr!("Пропустить")),
                ("abort", tr!("Прервать")),
            ] {
                if op == "merge" && cmd == "skip" {
                    continue;
                }
                if ui.button(label).clicked() {
                    let action = if op == "merge" {
                        format!("merge_{cmd}")
                    } else {
                        cmd.to_owned()
                    };
                    out.push(("operation".into(), json!({"op":action})));
                }
            }
        });
    }
    if node["conflict"].is_object() {
        merge(ui, pal, node, &node["conflict"], out);
    } else if node["plan"].is_object() {
        plan(ui, pal, node, &node["plan"], out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn merge_preserves_clean_context_and_handles_diff3() {
        let mut s="ok\n<<<<<<< HEAD\nA\n||||||| base\nold\n=======\nB\n>>>>>>> topic\nmore\n<<<<<<< HEAD\ncat\n=======\n>>>>>>> topic\n".to_string();
        let (i, j, a, b) = range(&s).unwrap();
        assert_eq!((a, b), ("A\n", "B\n"));
        s.replace_range(i..j, "B\n");
        let (i, j, a, b) = range(&s).unwrap();
        assert_eq!((a, b), ("cat\n", ""));
        s.replace_range(i..j, "cat\n");
        assert_eq!(s, "ok\nB\nmore\ncat\n");
        assert!(range(&s).is_none());
    }
}
