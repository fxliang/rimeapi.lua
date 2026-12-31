use crate::{
    ai::Message,
    workspace::{read_text, write_json, Workspace},
};
use anyhow::{ensure, Result};

#[derive(Default)]
pub struct Conversation {
    pub messages: Vec<Message>,
}

impl Conversation {
    pub fn load(ws: &Workspace) -> Result<Self> {
        let path = ws.root.join("conversation.json");
        if !path.exists() {
            return Ok(Self::default());
        }
        let messages: Vec<Message> = serde_json::from_str(&read_text(&path, 2 * 1024 * 1024)?)?;
        ensure!(messages.len() <= 64, "conversation has too many messages");
        ensure!(
            messages
                .iter()
                .all(|m| matches!(m.role.as_str(), "user" | "assistant")),
            "invalid conversation role"
        );
        ensure!(
            messages.iter().map(|m| m.content.len()).sum::<usize>() <= 256 * 1024,
            "conversation exceeds size limit"
        );
        Ok(Self { messages })
    }

    pub fn push(&mut self, role: &str, text: String) {
        self.append(role, text, false);
    }

    pub fn push_output(&mut self, text: String) {
        self.append("assistant", text, true);
    }

    fn append(&mut self, role: &str, text: String, command_output: bool) {
        let mut content: String = text.chars().take(64 * 1024).collect();
        if content.len() < text.len() {
            content.push_str("\n[Long output shortened; inspect the saved proposal/report for complete details.]");
        }
        self.messages.push(Message {
            role: role.into(),
            content,
            checkpoint: None,
            command_output,
        });
        while self.messages.len() > 64
            || self.messages.iter().map(|m| m.content.len()).sum::<usize>() > 256 * 1024
        {
            self.messages.remove(0);
        }
    }

    pub fn save(&self, ws: &Workspace) -> Result<()> {
        ws.verify()?;
        write_json(&ws.root.join("conversation.json"), &self.messages)
    }

    pub fn text(&self) -> String {
        self.messages
            .iter()
            .map(|m| {
                format!(
                    "{}\n{}\n\n",
                    if m.role == "user" { "You" } else { "Assistant" },
                    m.content
                )
            })
            .collect()
    }

    pub fn lines(&self) -> Vec<(bool, String)> {
        self.messages
            .iter()
            .map(|m| (m.role == "user", m.content.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_has_a_bounded_history_and_preserves_unicode() {
        let mut chat = Conversation::default();
        for _ in 0..100 {
            chat.push("user", "先看看配置，不要修改".repeat(1000));
        }
        assert!(chat.messages.len() <= 64);
        assert!(chat.messages.iter().map(|m| m.content.len()).sum::<usize>() <= 256 * 1024);
        assert!(chat.text().contains("先看看配置"));
    }
}
